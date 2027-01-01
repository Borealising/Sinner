#import "SaveLibrary.h"
#import <CommonCrypto/CommonDigest.h>
#import <stdio.h>
#import <fcntl.h>
#import <sys/stat.h>
#import <errno.h>
#import <unistd.h>

// Names, pins and locks belong to a slot. They never go into the snapshot,
// so pre-0.0.9 snapshots and copies made in Files keep their original format.
static NSFileManager *files(void) { return NSFileManager.defaultManager; }
static NSString *join(NSString *folder, NSString *name) {
    return [folder stringByAppendingPathComponent:name];
}
// Rust writes paths relative to the working directory. Normalize only
// existing parents so /private/var and /var agree even for a new slot.
static NSString *absoluteDirectory(NSString *path) {
    return [(path.isAbsolutePath ? path : join(files().currentDirectoryPath, path)) stringByStandardizingPath];
}
static NSString *sidecar(NSString *file, NSString *ext) {
    return [file.stringByDeletingPathExtension stringByAppendingPathExtension:ext];
}
static NSDictionary *attributes(NSString *path) {
    return path.length ? [files() attributesOfItemAtPath:path error:NULL] : nil;
}
static BOOL directory(NSString *path) {
    return [attributes(path).fileType isEqual:NSFileTypeDirectory];
}
static BOOL regular(NSDictionary *info) {
    return [info.fileType isEqual:NSFileTypeRegular] && [info[NSFileReferenceCount] unsignedLongLongValue] == 1;
}
static BOOL unchanged(NSDictionary *before, NSDictionary *after) {
    return [before.fileType isEqual:after.fileType] &&
           before.fileSystemFileNumber == after.fileSystemFileNumber &&
           before.fileSize == after.fileSize &&
           [before.fileModificationDate isEqual:after.fileModificationDate];
}
static BOOL fail(NSError **error, NSString *why) {
    if (error) *error = [NSError errorWithDomain:@"Sinner.SaveLibrary" code:1
                                      userInfo:@{NSLocalizedDescriptionKey:why}];
    return NO;
}
static BOOL ensure(NSString *path, NSError **error) {
    if (!attributes(path) && ![files() createDirectoryAtPath:path withIntermediateDirectories:NO
                                                  attributes:nil error:error]) return NO;
    return directory(path) || fail(error, @"A save folder is unavailable. Check Files and try again.");
}
static NSDictionary *record(NSString *path) {
    NSDictionary *info = attributes(path);
    if (!regular(info) || info.fileSize > 128 * 1024) return nil;
    return [NSDictionary dictionaryWithContentsOfURL:[NSURL fileURLWithPath:path] error:NULL];
}
static BOOL writeRecord(NSDictionary *values, NSString *path, NSError **error) {
    if (attributes(path) && !regular(attributes(path))) return fail(error, @"Invalid save information file.");
    NSData *data = [NSPropertyListSerialization dataWithPropertyList:values
                                format:NSPropertyListBinaryFormat_v1_0 options:0 error:error];
    return data && [data writeToFile:path options:NSDataWritingAtomic error:error];
}
static NSString *cleanName(id value) {
    if (![value isKindOfClass:NSString.class] || [value length] > 256) return @"";
    NSString *name = [[value componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet]
                      componentsJoinedByString:@" "];
    name = [name stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (name.length <= 48) return name;
    return [name substringWithRange:[name rangeOfComposedCharacterSequencesForRange:NSMakeRange(0, 48)]];
}
static NSNumber *slotNumber(NSString *file) {
    if ([file isEqual:@"quick.ffxsnap"]) return @0;
    if (![file hasPrefix:@"state_"]) return nil;
    NSInteger n = [file substringFromIndex:6].integerValue;
    if (n <= 0 || n >= UINT32_MAX) return nil;
    return [file isEqual:[NSString stringWithFormat:@"state_%ld.ffxsnap", (long)n]] ? @(n) : nil;
}
static NSString *slotName(NSNumber *n) {
    return n.unsignedIntValue ? [NSString stringWithFormat:@"state_%@.ffxsnap", n] : @"quick.ffxsnap";
}
static NSDictionary *metadata(NSString *path) {
    NSString *info = sidecar(path, @"sinner.plist");
    NSDictionary *m = record(info);
    BOOL damaged = attributes(info) && (!m || ![m[@"locked"] isKindOfClass:NSNumber.class]);
    return @{@"name":cleanName(m[@"name"]), @"locked":@(damaged || [m[@"locked"] isEqual:@YES]),
             @"favorite":@([m[@"favorite"] isEqual:@YES])};
}
static NSString *displayDate(NSDate *date) {
    return [NSDateFormatter localizedStringFromDate:date dateStyle:NSDateFormatterMediumStyle
                                         timeStyle:NSDateFormatterShortStyle];
}
static NSArray *sorted(NSArray *items, SinnerSaveOrder order) {
    NSSortDescriptor *date = [NSSortDescriptor sortDescriptorWithKey:@"date" ascending:order == SinnerOldest];
    NSSortDescriptor *slot = [NSSortDescriptor sortDescriptorWithKey:@"slot" ascending:order != SinnerNewest];
    return [items sortedArrayUsingDescriptors:order == SinnerSlotNumber ? @[slot] : @[date,slot]];
}
// Hash archived snapshots in bounded chunks. This also detects damage that
// preserves file lengths and block headers. Old live files have no checksum.
static NSData *digestOf(NSString *path) {
    NSDictionary *before = attributes(path);
    if (!regular(before) || before.fileSize > (256ull<<20)) return nil;
    int fd = open(path.fileSystemRepresentation, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return nil;
    struct stat opened;
    if (fstat(fd, &opened) || !S_ISREG(opened.st_mode) || opened.st_nlink != 1 ||
        opened.st_ino != before.fileSystemFileNumber || opened.st_size != (off_t)before.fileSize) {
        close(fd);
        return nil;
    }
    CC_SHA256_CTX c;
    CC_SHA256_Init(&c);
    unsigned char buf[32768], digest[CC_SHA256_DIGEST_LENGTH];
    size_t total = 0;
    ssize_t count = -1;
    while (total <= before.fileSize) {
        count = read(fd, buf, sizeof buf);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) break;
        CC_SHA256_Update(&c, buf, (CC_LONG)count);
        total += (size_t)count;
    }
    if (close(fd) || total != before.fileSize || count != 0 || !unchanged(before, attributes(path))) return nil;
    CC_SHA256_Final(digest, &c);
    return [NSData dataWithBytes:digest length:sizeof digest];
}
static BOOL copyChecked(NSString *source, NSString *dest, NSError **error) {
    NSDictionary *info = attributes(source);
    if (!regular(info)) return fail(error, @"The source save changed. Reopen the list.");
    if (![files() copyItemAtPath:source toPath:dest error:error]) return NO;
    return (regular(attributes(dest)) && [files() contentsEqualAtPath:source andPath:dest] &&
            unchanged(info, attributes(source))) || fail(error, @"Could not verify the copy.");
}

@implementation SinnerSaveLibrary
+ (instancetype)current {
    // Match Rust even when the importer chose a folder after process start.
    const char *states=getenv("FFX_STATES"), *card=getenv("FFX_MC_DIR"), *base=getenv("FFX_DATA_DIR");
    return [[self alloc] initWithStates:states ? @(states) : (base ? join(@(base), @"states") : @"states")
                                   card:card ? @(card) : @"memcard0"];
}
- (instancetype)initWithStates:(NSString *)states card:(NSString *)card {
    if (!(self = [super init])) return nil;
    _directory = absoluteDirectory(states);
    _card = absoluteDirectory(card);
    return self;
}
- (NSString *)recovery { return join(_directory, @"Recovery"); }
- (NSString *)backups { return join(_card.stringByDeletingLastPathComponent, @"Card Backups"); }

- (NSArray<NSDictionary *> *)slots:(SinnerSaveOrder)order {
    if (!directory(_directory)) return @[];
    NSMutableArray *items = [NSMutableArray array];
    for (NSString *file in [files() contentsOfDirectoryAtPath:_directory error:NULL]) {
        NSNumber *slot = slotNumber(file);
        if (!slot) continue;
        NSString *path = join(_directory, file);
        NSDictionary *info = attributes(path);
        if (!regular(info) || !info.fileModificationDate) continue;
        NSMutableDictionary *item = [metadata(path) mutableCopy];
        if (order == SinnerFavorites && ![item[@"favorite"] boolValue]) continue;
        NSString *name = item[@"name"];
        NSString *title = [NSString stringWithFormat:@"%@%@#%@  %@",
            [item[@"favorite"] boolValue] ? @"★  " : @"", [item[@"locked"] boolValue] ? @"🔒  " : @"",
            slot, name.length ? name : displayDate(info.fileModificationDate)];
        [item addEntriesFromDictionary:@{@"path":path, @"slot":slot, @"info":info, @"title":title,
            @"date":info.fileModificationDate, @"sizeOK":@(info.fileSize >= (32ull<<20) && info.fileSize <= (256ull<<20))}];
        [items addObject:[item copy]];
    }
    return sorted(items, order);
}
// Read only directory metadata for this menu. slotAction validates the
// exact file and its checksum before the running game can be replaced.
- (NSArray<NSDictionary *> *)recentSlots {
    NSMutableArray *recent=[NSMutableArray arrayWithCapacity:3];
    for (NSDictionary *slot in [self slots:SinnerNewest]) {
        if (![slot[@"sizeOK"] boolValue]) continue;
        [recent addObject:slot];
        if (recent.count==3) break;
    }
    return recent.copy;
}
- (BOOL)isCurrent:(NSDictionary *)item {
    NSString *path = item[@"path"];
    NSDictionary *info = attributes(path);
    if (!regular(info) || !unchanged(item[@"info"], info) || !directory(_directory)) return NO;
    if (item[@"archive"]) {
        NSString *key = item[@"archive"];
        NSString *folder = join(self.recovery, key);
        return [[NSUUID alloc] initWithUUIDString:key] && directory(self.recovery) &&
               directory(folder) && [path isEqual:join(folder, @"save.ffxsnap")];
    }
    NSDictionary *m = metadata(path);
    return [path isEqual:join(_directory, slotName(item[@"slot"]))] &&
           [m[@"locked"] isEqual:item[@"locked"]] && [m[@"favorite"] isEqual:item[@"favorite"]] &&
           [m[@"name"] isEqual:item[@"name"]];
}
- (BOOL)edit:(NSDictionary *)item name:(NSString *)name favorite:(BOOL)favorite
      locked:(BOOL)locked error:(NSError **)error {
    if (item[@"archive"] || ![self isCurrent:item])
        return fail(error, @"This save changed. Reopen the list.");
    return writeRecord(@{@"name":cleanName(name), @"favorite":@(favorite), @"locked":@(locked)},
                       sidecar(item[@"path"], @"sinner.plist"), error);
}

- (BOOL)archive:(NSDictionary *)item remove:(BOOL)remove error:(NSError **)error {
    NSString *path = item[@"path"];
    if (![self isCurrent:item] || item[@"archive"])
        return fail(error, @"This save changed. Reopen the list.");
    NSDictionary *m = metadata(path);
    if ([m[@"locked"] boolValue]) return fail(error, @"Unlock this save before changing it.");
    if (!ensure(self.recovery, error)) return NO;
    NSString *key = NSUUID.UUID.UUIDString;
    NSString *folder = join(self.recovery, key);
    NSString *tmp = join(self.recovery, [@"." stringByAppendingString:key]);
    if (![files() createDirectoryAtPath:tmp withIntermediateDirectories:NO attributes:nil error:error]) return NO;
    NSString *snapshot = join(tmp, @"save.ffxsnap");
    NSString *preview = sidecar(path, @"ppm");
    NSDictionary *thumb = attributes(preview);
    BOOL hasPreview = regular(thumb) && thumb.fileSize <= 100000;
    NSDictionary *receipt = @{@"slot":item[@"slot"], @"date":NSDate.date, @"name":m[@"name"],
                              @"favorite":m[@"favorite"], @"removed":@(remove)};
    BOOL copied = copyChecked(path, snapshot, error);
    NSData *checksum = copied ? digestOf(snapshot) : nil;
    NSMutableDictionary *manifest = receipt.mutableCopy;
    if (checksum) manifest[@"sha256"] = checksum;
    BOOL ok = checksum &&
              (!hasPreview || copyChecked(preview, sidecar(snapshot, @"ppm"), error)) &&
              writeRecord(manifest, join(tmp, @"record.plist"), error) &&
              [manifest isEqual:record(join(tmp, @"record.plist"))] &&
              [self isCurrent:item] && [m isEqual:metadata(path)] &&
              [files() moveItemAtPath:tmp toPath:folder error:error];
    if (!ok) {
        [files() removeItemAtPath:tmp error:NULL];
        return fail(error, @"Could not protect the previous save. Check free space and try again.");
    }
    if (![self isCurrent:item] || ![m isEqual:metadata(path)])
        return fail(error, @"This save changed while it was being copied. Reopen the list.");
    if (!remove) return YES;
    if (![files() removeItemAtPath:path error:error]) return NO;
    if (hasPreview && unchanged(thumb, attributes(preview))) [files() removeItemAtPath:preview error:NULL];
    [files() removeItemAtPath:sidecar(path, @"sinner.plist") error:NULL];
    return YES;
}
- (NSArray<NSDictionary *> *)recovered {
    if (!directory(_directory) || !directory(self.recovery)) return @[];
    NSMutableArray *items = [NSMutableArray array];
    for (NSString *key in [files() contentsOfDirectoryAtPath:self.recovery error:NULL]) {
        NSString *folder = join(self.recovery, key);
        if (![[NSUUID alloc] initWithUUIDString:key] || !directory(folder)) continue;
        NSString *path = join(folder, @"save.ffxsnap");
        NSDictionary *rec = record(join(folder, @"record.plist"));
        NSDictionary *info = attributes(path);
        if (![rec[@"slot"] isKindOfClass:NSNumber.class] || ![rec[@"date"] isKindOfClass:NSDate.class]
            || !regular(info)) continue;
        NSString *name = cleanName(rec[@"name"]);
        NSString *verb = [rec[@"removed"] isEqual:@YES] ? @"Deleted" : @"Before replace";
        NSString *title = [NSString stringWithFormat:@"%@ · #%@  %@", verb, rec[@"slot"], name];
        [items addObject:@{@"path":path, @"archive":key, @"slot":rec[@"slot"], @"title":title,
                           @"date":rec[@"date"], @"info":info, @"name":name, @"receipt":rec,
                           @"favorite":@([rec[@"favorite"] isEqual:@YES])}];
    }
    return sorted(items, SinnerNewest);
}
- (BOOL)verifyCopy:(NSDictionary *)item error:(NSError **)error {
    if (![self isCurrent:item]) return fail(error, @"The save changed. Reopen the list.");
    if (!item[@"archive"]) return YES;
    NSString *folder = [item[@"path"] stringByDeletingLastPathComponent];
    NSDictionary *receipt = record(join(folder, @"record.plist"));
    NSData *digest = digestOf(item[@"path"]);
    return ([receipt isEqual:item[@"receipt"]] && [digest isEqual:receipt[@"sha256"]]) ||
           fail(error, @"The recovery checksum does not match. The original file was left in place.");
}
- (NSUInteger)nextFreeSlot:(NSError **)error {
    // Include previews and labels from an interrupted write. Files can also
    // contain a manually supplied high number, so wrap to a free gap.
    NSArray *filesHere = [files() contentsOfDirectoryAtPath:_directory error:error];
    if (!filesHere) return 0;
    NSMutableIndexSet *used = [NSMutableIndexSet indexSet];
    for (NSString *file in filesHere) {
        if (![file.lowercaseString hasPrefix:@"state_"]) continue;
        NSInteger n = [file substringFromIndex:6].integerValue;
        if (n > 0 && n < UINT32_MAX) [used addIndex:(NSUInteger)n];
    }
    if (!used.count) return 1;
    if (used.lastIndex < UINT32_MAX - 1) return used.lastIndex + 1;
    NSUInteger next = 1;
    while (next < UINT32_MAX && [used containsIndex:next]) next++;
    if (next < UINT32_MAX) return next;
    fail(error, @"No free save number.");
    return 0;
}
// The emulator has finished writing and syncing a private temporary file.
// Only a replacement confirmed in Glass may overwrite an existing snapshot.
// A regular save uses an exclusive rename even if Files races slot selection.
- (int)publishSnapshot:(NSString *)temporary to:(NSString *)destination replacing:(NSDictionary *)item {
    if (!directory(_directory) || ![absoluteDirectory(temporary.stringByDeletingLastPathComponent) isEqual:_directory] ||
        ![absoluteDirectory(destination.stringByDeletingLastPathComponent) isEqual:_directory] ||
        !slotNumber(destination.lastPathComponent) || ![temporary.lastPathComponent hasPrefix:@".snapshot-"]) return EINVAL;
    temporary = join(_directory, temporary.lastPathComponent);
    destination = join(_directory, destination.lastPathComponent);
    if (!regular(attributes(temporary))) return EINVAL;
    if (item) {
        if (item[@"archive"] || [item[@"locked"] boolValue] || ![destination isEqual:item[@"path"]] ||
            ![self isCurrent:item]) return EBUSY;
    } else if (attributes(sidecar(destination, @"sinner.plist")) || attributes(sidecar(destination, @"ppm"))) {
        return EEXIST;
    }
    NSString *preview = sidecar(destination, @"ppm");
    NSDictionary *prior = item ? attributes(preview) : nil;
    if (renamex_np(temporary.fileSystemRepresentation, destination.fileSystemRepresentation,
                   item ? 0 : RENAME_EXCL) != 0) return errno;
    // Recovery retains the original thumbnail. A missed or delayed GPU
    // readback must never display it beside a different save.
    if (regular(prior) && unchanged(prior, attributes(preview)))
        [files() removeItemAtPath:preview error:NULL];
    return 0;
}
- (NSNumber *)importSnapshot:(NSString *)source check:(BOOL (^)(NSString *))check error:(NSError **)error {
    NSDictionary *info = attributes(source);
    if (![source.pathExtension.lowercaseString isEqual:@"ffxsnap"] || !regular(info) ||
        info.fileSize < (32ull<<20) || info.fileSize > (256ull<<20) || !check) {
        fail(error, @"Select a complete .ffxsnap file from your English PAL game.");
        return nil;
    }
    if (!ensure(_directory, error)) return nil;
    NSUInteger next = [self nextFreeSlot:error];
    if (!next) return nil;
    NSString *stage = join(_directory, [@".import-" stringByAppendingString:NSUUID.UUID.UUIDString]);
    if (!copyChecked(source, stage, error) || !check(stage)) {
        [files() removeItemAtPath:stage error:NULL];
        fail(error, @"This quick save did not pass verification. No slot was changed.");
        return nil;
    }
    if (![files() moveItemAtPath:stage toPath:join(_directory, slotName(@(next))) error:error]) {
        [files() removeItemAtPath:stage error:NULL];
        return nil;
    }
    return @(next);
}
- (BOOL)exportSnapshot:(NSDictionary *)item to:(NSString *)target error:(NSError **)error {
    if (![self verifyCopy:item error:error]) return NO;
    return copyChecked(item[@"path"], target, error);
}
- (NSNumber *)duplicate:(NSDictionary *)item error:(NSError **)error {
    if (![self verifyCopy:item error:error]) return nil;
    if ([item[@"info"] fileSize] > (256ull<<20)) {
        fail(error, @"This file is too large to be a quick save.");
        return nil;
    }
    NSUInteger next = [self nextFreeSlot:error];
    if (!next) return nil;
    NSString *source = item[@"path"];
    NSString *target = join(_directory, slotName(@(next)));
    NSString *tmp = join(_directory, [@"." stringByAppendingString:NSUUID.UUID.UUIDString]);
    if (![files() createDirectoryAtPath:tmp withIntermediateDirectories:NO attributes:nil error:error]) return nil;
    NSString *copy = join(tmp, @"new.ffxsnap");
    NSString *preview = sidecar(source, @"ppm");
    NSDictionary *thumb = attributes(preview);
    BOOL hasPreview = regular(thumb) && thumb.fileSize <= 100000;
    NSString *label = sidecar(target, @"sinner.plist");
    NSString *image = sidecar(target, @"ppm");
    // Publish the snapshot last. Never replace an existing file.
    NSDictionary *values = @{@"name":item[@"name"] ?: @"", @"favorite":item[@"favorite"] ?: @NO, @"locked":@NO};
    BOOL ready = copyChecked(source, copy, error) &&
        writeRecord(values, join(tmp, @"info"), error) &&
        (!hasPreview || copyChecked(preview, join(tmp, @"image"), error)) &&
        [self isCurrent:item] && !attributes(target);
    BOOL wroteLabel = ready && [files() moveItemAtPath:join(tmp, @"info") toPath:label error:error];
    BOOL wrotePreview = wroteLabel && hasPreview &&
                       [files() moveItemAtPath:join(tmp, @"image") toPath:image error:error];
    BOOL ok = wroteLabel && (!hasPreview || wrotePreview) &&
        [files() moveItemAtPath:copy toPath:target error:error];
    if (!ok) {
        if (wroteLabel) [files() removeItemAtPath:label error:NULL];
        if (wrotePreview) [files() removeItemAtPath:image error:NULL];
        fail(error, @"Could not finish the copy. Check free space and reopen the list.");
    }
    [files() removeItemAtPath:tmp error:NULL];
    return ok ? @(next) : nil;
}
- (BOOL)discard:(NSDictionary *)item error:(NSError **)error {
    if (!item[@"archive"] || ![self isCurrent:item])
        return fail(error, @"This recovery copy has changed. Reopen the list.");
    NSString *folder = [item[@"path"] stringByDeletingLastPathComponent];
    if (![self verifyCopy:item error:error]) return NO;
    NSArray *contents = [files() contentsOfDirectoryAtPath:folder error:error];
    if (!contents) return NO;
    for (NSString *name in contents) {
        if (![@[@"save.ffxsnap", @"save.ppm", @"record.plist"] containsObject:name] ||
            !regular(attributes(join(folder, name))))
            return fail(error, @"Unexpected files in this recovery folder. Review it in Files.");
    }
    return [files() removeItemAtPath:folder error:error];
}

#pragma mark - Memory cards

// Each English PAL slot has a data file and two icon files. Restrict the
// restore path to this layout. A card from before the checksummed backups
// can be inspected and restored with an explicit legacy warning.
static NSString *const receiptName = @"Sinner-card.plist";
static BOOL slotDirectory(NSString *name) {
    if (name.length != 20 || ![name hasPrefix:@"BESCES-50490FF0906"]) return NO;
    for (NSUInteger i=18; i<20; i++) {
        unichar c = [name characterAtIndex:i];
        if (c < '0' || c > '9') return NO;
    }
    return YES;
}
static NSArray *cardNames(NSString *slot) {
    return @[slot, @"icon.sys", [NSString stringWithFormat:@"010906%@.ico", [slot substringFromIndex:18]]];
}
static const NSUInteger cardSizes[] = {25848, 964, 33688};
static NSDictionary *scanCard(NSString *path, BOOL backup, NSError **error) {
    if (!directory(path)) { fail(error, @"No memory card folder."); return nil; }
    NSArray *entries = [files() contentsOfDirectoryAtPath:path error:error];
    if (!entries) return nil;
    NSMutableDictionary *result = [NSMutableDictionary dictionary];
    for (NSString *slot in entries) {
        if (backup && [slot isEqual:receiptName]) continue;
        NSString *folder = join(path, slot);
        if (!slotDirectory(slot) || !directory(folder)) {
            fail(error, @"The folder contains files outside the English PAL card layout.");
            return nil;
        }
        NSArray *required = cardNames(slot);
        NSArray *names = [files() contentsOfDirectoryAtPath:folder error:error];
        if (names.count != required.count) {
            fail(error, @"A card slot is incomplete or contains unexpected files.");
            return nil;
        }
        for (NSString *name in names) {
            NSString *file = join(folder, name);
            NSDictionary *info = attributes(file);
            NSUInteger i = [required indexOfObject:name];
            if (i == NSNotFound || !regular(info) || info.fileSize != cardSizes[i]) {
                fail(error, @"A card file is missing, linked or has an unexpected size.");
                return nil;
            }
            NSData *data = [NSData dataWithContentsOfFile:file options:0 error:error];
            if (data.length != info.fileSize || !unchanged(info, attributes(file))) {
                fail(error, @"A card file changed during verification.");
                return nil;
            }
            uint8_t digest[CC_SHA256_DIGEST_LENGTH];
            CC_SHA256(data.bytes, (CC_LONG)data.length, digest);
            result[join(slot, name)] = [NSData dataWithBytes:digest length:sizeof digest];
        }
    }
    if (!result.count) { fail(error, @"No card saves yet. Save at a sphere first."); return nil; }
    return result;
}
static NSString *backupName(NSString *kind) {
    NSDateFormatter *fmt = [NSDateFormatter new];
    fmt.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
    fmt.dateFormat = @"yyyy-MM-dd HH-mm-ss";
    return [NSString stringWithFormat:@"%@ %@ %@", kind, [fmt stringFromDate:NSDate.date],
                     [NSUUID.UUID.UUIDString substringToIndex:8]];
}
static BOOL legacyName(NSString *name) {
    return [name rangeOfString:@"^[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}-[0-9]{2}-[0-9]{2}$"
                       options:NSRegularExpressionSearch].location != NSNotFound;
}
static BOOL writeReceipt(NSString *folder, NSString *kind, NSDictionary *hashes, NSError **error) {
    return writeRecord(@{@"version":@1, @"kind":kind, @"files":hashes, @"date":NSDate.date},
                       join(folder, receiptName), error);
}
- (NSDictionary *)cardSummary {
    NSUInteger count = 0;
    NSDate *latest = NSDate.distantPast;
    if (directory(_card)) {
        for (NSString *slot in [files() contentsOfDirectoryAtPath:_card error:NULL]) {
            NSString *path = join(_card, slot);
            if (!slotDirectory(slot) || !directory(path)) continue;
            NSDictionary *info = attributes(join(path, slot));
            if (regular(info) && info.fileSize == 25848) {
                latest = [latest laterDate:info.fileModificationDate];
                count++;
            }
        }
    }
    return @{@"slots":@(count), @"date":latest};
}
- (NSArray<NSDictionary *> *)cardBackups {
    if (!directory(self.backups)) return @[];
    NSMutableArray *items = [NSMutableArray array];
    for (NSString *key in [files() contentsOfDirectoryAtPath:self.backups error:NULL]) {
        if ([key hasPrefix:@"."]) continue;
        NSString *path = join(self.backups, key);
        NSDictionary *info = attributes(path);
        if (![info.fileType isEqual:NSFileTypeDirectory]) continue;
        NSDictionary *receipt = record(join(path, receiptName));
        NSString *kind = [receipt[@"kind"] isKindOfClass:NSString.class] ? receipt[@"kind"] : @"";
        if (![key hasPrefix:[kind stringByAppendingString:@" "]] ||
            ![@[@"Manual", @"Automatic", @"Before restore", @"Imported"] containsObject:kind]) kind = @"";
        BOOL old = legacyName(key) && !attributes(join(path, receiptName));
        if (old) kind = @"Legacy";
        NSUInteger slots = 0;
        for (NSString *slot in [files() contentsOfDirectoryAtPath:path error:NULL])
            if (slotDirectory(slot)) slots++;
        NSDate *date = [receipt[@"date"] isKindOfClass:NSDate.class] ? receipt[@"date"] : info.fileModificationDate;
        [items addObject:@{@"name":key, @"path":path, @"kind":kind, @"date":date,
                           @"slots":@(slots), @"info":info, @"legacy":@(old)}];
    }
    return [items sortedArrayUsingDescriptors:@[[NSSortDescriptor sortDescriptorWithKey:@"date" ascending:NO]]];
}
- (BOOL)currentCardBackup:(NSDictionary *)backup {
    NSString *name = backup[@"name"];
    if (!name.length || ![name isEqual:name.lastPathComponent] || [name hasPrefix:@"."]) return NO;
    NSString *path = join(self.backups, name);
    return directory(self.backups) && [path isEqual:backup[@"path"]] &&
           directory(path) && unchanged(backup[@"info"], attributes(path));
}
- (NSDictionary *)checkedManifest:(NSDictionary *)backup error:(NSError **)error {
    if (![self currentCardBackup:backup]) {
        fail(error, @"The backup changed. Reopen the list.");
        return nil;
    }
    NSString *path = backup[@"path"];
    NSDictionary *values = scanCard(path, YES, error);
    if (!values) return nil;
    NSString *receipt = join(path, receiptName);
    if ([backup[@"legacy"] boolValue] && legacyName(backup[@"name"]) && !attributes(receipt)) return values;
    NSDictionary *m = record(receipt);
    if (![backup[@"kind"] length] || ![m[@"kind"] isEqual:backup[@"kind"]] ||
        ![m[@"date"] isEqual:backup[@"date"]] || ![m[@"version"] isEqual:@1] || ![m[@"files"] isEqual:values]) {
        fail(error, @"This backup failed verification. The current card was left alone.");
        return nil;
    }
    return values;
}
- (BOOL)verifyCard:(NSDictionary *)backup error:(NSError **)error {
    return [self checkedManifest:backup error:error] != nil;
}
#pragma mark - Read-only checks

- (SinnerSaveStatus)checkSnapshot:(NSDictionary *)item reader:(SinnerSnapshotReader)read error:(NSError **)error {
    if (![self verifyCopy:item error:error]) return SinnerUnreadable;
    uint64_t size = [item[@"info"] fileSize];
    if (size < (32ull<<20) || size > (256ull<<20)) {
        fail(error, @"Unexpected size. The save may be incomplete.");
        return SinnerUnreadable;
    }
    uint8_t result = read(item[@"path"]);
    if (![self isCurrent:item]) {
        fail(error, @"The file changed while being checked. Reopen the list.");
        return SinnerUnreadable;
    }
    if (result != SinnerChecksummed && result != SinnerLayoutOnly) {
        fail(error, @"The save could not be verified. It may be damaged or incompatible.");
        return SinnerUnreadable;
    }
    return result;
}

static NSDictionary *unavailable(NSString *title) {
    return @{@"title":title, @"status":@(SinnerUnreadable),
             @"detail":@"Missing, linked or unrecognized. Review the folder in Files."};
}

- (NSArray<NSDictionary *> *)checkSaves:(NSProgress *)job latestOnly:(BOOL)latest
                                  reader:(SinnerSnapshotReader)read update:(SinnerSaveProgress)update {
    if (job.cancelled) return nil;
    NSArray *slots = [self slots:SinnerNewest];
    NSMutableArray *snapshots = [slots mutableCopy];
    NSMutableArray *rows = [NSMutableArray array];
    NSArray *backups = @[];
    BOOL live = NO;
    if (!latest) {
        [snapshots addObjectsFromArray:self.recovered];
        backups = self.cardBackups;
        NSArray *contents = directory(_card) ? [files() contentsOfDirectoryAtPath:_card error:NULL] : nil;
        live = attributes(_card) && (!contents || contents.count != 0);
        // Enumeration for normal play hides links and malformed entries.
        // Surface problems here without passing these paths to a reader.
        NSMutableSet *known = [NSMutableSet set];
        for (NSDictionary *item in snapshots) [known addObject:item[@"archive"] ?: item[@"slot"]];
        for (NSString *folder in @[_directory, self.recovery, self.backups]) {
            if ([folder isEqual:self.recovery] && !directory(_directory)) continue;
            if (!attributes(folder)) continue;
            NSArray *names = directory(folder) ? [files() contentsOfDirectoryAtPath:folder error:NULL] : nil;
            if (!names) {
                [rows addObject:unavailable(folder.lastPathComponent)];
                continue;
            }
            for (NSString *name in names) {
                if ([folder isEqual:_directory]) {
                    NSNumber *n = slotNumber(name);
                    if (n && ![known containsObject:n])
                        [rows addObject:unavailable([NSString stringWithFormat:@"Quick save #%@", n])];
                } else if ([folder isEqual:self.recovery]) {
                    if ([[NSUUID alloc] initWithUUIDString:name] && ![known containsObject:name])
                        [rows addObject:unavailable(@"Incomplete recovery copy")];
                } else if (![name hasPrefix:@"."] && !directory(join(folder,name))) {
                    [rows addObject:unavailable(@"Card backup")];
                }
            }
        }
    }
    NSUInteger total = rows.count + snapshots.count + backups.count + (live ? 1 : 0);
    update(rows.count, total);
    for (NSDictionary *item in snapshots) {
        if (job.cancelled) return nil;
        @autoreleasepool {
            NSError *error = nil;
            SinnerSaveStatus status = [self checkSnapshot:item reader:read error:&error];
            NSString *title = [NSString stringWithFormat:@"%@  ·  %@", item[@"archive"] ? @"Recovery" : @"Quick save", item[@"title"]];
            NSString *detail = status == SinnerChecksummed ? @"Layout and checksum match" :
                status == SinnerLayoutOnly ? @"Layout only  ·  No internal checksum" : error.localizedDescription;
            [rows addObject:@{@"snapshot":item, @"status":@(status), @"title":title, @"detail":detail}];
            update(rows.count, total);
            if (latest && status != SinnerUnreadable) break;
        }
    }
    if (job.cancelled) return nil;
    if (live) {
        BOOL ok = scanCard(_card, NO, NULL) != nil;
        [rows addObject:@{@"title":@"Current memory card", @"status":@(ok ? SinnerLayoutOnly : SinnerUnreadable),
            @"detail":ok ? @"Slot layout and file sizes match" : @"Incomplete or unexpected card files. Review your backups."}];
        update(rows.count, total);
    }
    for (NSDictionary *item in backups) {
        if (job.cancelled) return nil;
        @autoreleasepool {
            BOOL ok = [self verifyCard:item error:NULL];
            BOOL legacy = [item[@"legacy"] boolValue];
            NSString *title = [NSString stringWithFormat:@"%@ backup  ·  %@",
                [item[@"kind"] length] ? item[@"kind"] : @"Card", displayDate(item[@"date"])];
            [rows addObject:@{@"backup":item, @"title":title,
                @"status":@(!ok ? SinnerUnreadable : legacy ? SinnerLayoutOnly : SinnerChecksummed),
                @"detail":!ok ? @"Card backup failed verification" :
                    legacy ? @"Layout only  ·  Older backup" : @"All card file checksums match"}];
            update(rows.count, total);
        }
    }
    return job.cancelled ? nil : [rows copy];
}

- (NSString *)backupCard:(BOOL)automatic error:(NSError **)error {
    NSDictionary *hashes = scanCard(_card, NO, error);
    if (!hashes || !ensure(self.backups, error)) return nil;
    NSString *kind = automatic ? @"Automatic" : @"Manual";
    NSMutableArray *prior = [NSMutableArray array];
    if (automatic) {
        for (NSDictionary *backup in self.cardBackups) {
            if (![backup[@"kind"] isEqual:kind]) continue;
            [prior addObject:backup];
        }
        if (prior.count && [[self checkedManifest:prior.firstObject error:NULL] isEqual:hashes])
            return @""; // already protected
    }
    NSString *name = backupName(kind);
    NSString *temp = join(self.backups, [@"." stringByAppendingString:NSUUID.UUID.UUIDString]);
    if (![files() copyItemAtPath:_card toPath:temp error:error] ||
        ![hashes isEqual:scanCard(temp, NO, error)] || ![hashes isEqual:scanCard(_card, NO, error)] ||
        !writeReceipt(temp, kind, hashes, error) ||
        ![hashes isEqual:record(join(temp, receiptName))[@"files"]] ||
        ![files() moveItemAtPath:temp toPath:join(self.backups, name) error:error]) {
        [files() removeItemAtPath:temp error:NULL];
        fail(error, @"Could not verify the backup. Check free space and try again.");
        return nil;
    }
    // Only prune verified automatic copies, after publishing a complete new one.
    NSUInteger verified = 0;
    for (NSDictionary *old in prior) {
        if (![self verifyCard:old error:NULL]) continue;
        if (++verified > 2) [self discardCard:old error:NULL];
    }
    return name;
}
// A selective restore assembles a replacement *card* from one verified
// backup slot and every other slot on the live card. A stale preview or
// an unrecognized live file must stop it before the atomic exchange.
static NSDictionary *liveHashes(NSString *path, NSError **error) {
    if (!attributes(path)) return @{};
    if (directory(path)) {
        NSArray *names=[files() contentsOfDirectoryAtPath:path error:error];
        if (names && !names.count) return @{};
    }
    return scanCard(path, NO, error);
}
static NSArray *folders(NSDictionary *hashes) {
    NSSet *names=[NSSet setWithArray:[hashes.allKeys valueForKey:@"stringByDeletingLastPathComponent"]];
    return [names.allObjects sortedArrayUsingSelector:@selector(compare:)];
}
- (NSArray<NSDictionary *> *)slotsInBackup:(NSDictionary *)backup error:(NSError **)error {
    NSDictionary *hashes=[self checkedManifest:backup error:error];
    if (!hashes) return nil;
    NSDictionary *active=liveHashes(_card, error);
    if (!active) return nil;
    NSMutableArray *items=[NSMutableArray array];
    for (NSString *folder in folders(hashes)) {
        NSString *data=join(folder,folder);
        BOOL same=YES;
        for (NSString *file in cardNames(folder)) {
            NSString *key=join(folder,file);
            if (![active[key] isEqual:hashes[key]]) same=NO;
        }
        NSString *state=same?@"Identical":active[data]?@"Replace":@"Add";
        [items addObject:@{@"folder":folder, @"backup":backup[@"name"], @"state":state,
            @"number":@([folder substringFromIndex:18].integerValue+1),
            @"active":active, @"source":hashes}];
    }
    return items;
}
- (NSString *)restoreCard:(NSDictionary *)backup error:(NSError **)error {
    return [self restoreCard:backup selecting:nil error:error];
}
- (NSString *)restoreCard:(NSDictionary *)backup selecting:(NSDictionary *)selection error:(NSError **)error {
    NSDictionary *hashes = [self checkedManifest:backup error:error];
    if (!hashes) return nil;
    BOOL hadCard = attributes(_card) != nil;
    if (hadCard && !directory(_card)) {
        fail(error, @"The current memory card is not a folder.");
        return nil;
    }
    NSString *selected=selection[@"folder"];
    NSDictionary *expected=hashes;
    if (selection) {
        if (![selected isKindOfClass:NSString.class] || !slotDirectory(selected) ||
            ![selection[@"backup"] isEqual:backup[@"name"]] || !hashes[join(selected,selected)] ||
            ![hashes isEqual:selection[@"source"]] || ![liveHashes(_card, NULL) isEqual:selection[@"active"]]) {
            fail(error, @"The card or backup changed. Compare the slots again.");
            return nil;
        }
        NSMutableDictionary *merged=[selection[@"active"] mutableCopy];
        for (NSString *file in cardNames(selected)) {
            NSString *key=join(selected,file);
            merged[key]=hashes[key];
        }
        if ([merged isEqual:selection[@"active"]]) {
            fail(error, @"This slot is already on your card.");
            return nil;
        }
        expected=merged;
    }
    // Stage only verified slot directories. The receipt stays outside the game.
    NSString *name = backupName(@"Before restore");
    NSString *stage = join(self.backups, name);
    if (![files() createDirectoryAtPath:stage withIntermediateDirectories:NO attributes:nil error:error]) return nil;
    for (NSString *slot in folders(expected)) {
        NSString *from=!selection || [slot isEqual:selected]?backup[@"path"]:_card;
        if (![files() copyItemAtPath:join(from, slot) toPath:join(stage, slot) error:error]) {
            [files() removeItemAtPath:stage error:NULL];
            return nil;
        }
    }
    if (![expected isEqual:scanCard(stage, NO, error)] ||
        ![hashes isEqual:[self checkedManifest:backup error:NULL]] ||
        (selection && ![liveHashes(_card, NULL) isEqual:selection[@"active"]])) {
        [files() removeItemAtPath:stage error:NULL];
        fail(error, @"The card or backup changed during restore. No card was replaced.");
        return nil;
    }
    // One same-volume operation. There is no interval with a missing card,
    // and the previous directory, even if incomplete, is retained in Files.
    int flags = hadCard ? RENAME_SWAP : RENAME_EXCL;
    if (renamex_np(stage.fileSystemRepresentation, _card.fileSystemRepresentation, flags) != 0) {
        [files() removeItemAtPath:stage error:NULL];
        fail(error, @"The card could not be exchanged safely. No files were replaced.");
        return nil;
    }
    if (!hadCard) return @"";
    // The startup runtime may already have created an empty folder.
    // rmdir cannot remove files even if another process adds one now.
    if (rmdir(stage.fileSystemRepresentation) == 0) return @"";
    NSDictionary *previous = scanCard(stage, NO, NULL);
    if (previous) writeReceipt(stage, @"Before restore", previous, NULL);
    return name;
}
- (BOOL)discardCard:(NSDictionary *)backup error:(NSError **)error {
    // A backup changed in Files must be managed there. Never recursively
    // remove an unknown directory or a pre-upgrade backup.
    if ([backup[@"legacy"] boolValue] || ![self verifyCard:backup error:error]) return NO;
    return [files() removeItemAtPath:backup[@"path"] error:error];
}

#pragma mark - Portable card copies

// Binary .sinnercard v1. Each record carries a slot number and three fixed
// length payloads. Paths, preferences and unrelated files cannot enter it.
static const uint8_t cardHeader[] = {'S','I','N','N','E','R','C','A','R','D',1};
static NSUInteger cardRecordSize(void) { return 1 + cardSizes[0] + cardSizes[1] + cardSizes[2]; }
static NSData *checksum(const void *start, NSUInteger length) {
    uint8_t hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(start, (CC_LONG)length, hash);
    return [NSData dataWithBytes:hash length:sizeof hash];
}
static BOOL writeCard(NSString *folder, NSDictionary *hashes, NSString *target, NSError **error) {
    NSArray *slots = folders(hashes);
    if (!slots.count || slots.count > 100) return fail(error, @"Invalid number of card slots.");
    NSMutableData *out = [NSMutableData dataWithBytes:cardHeader length:sizeof cardHeader];
    uint8_t count = (uint8_t)slots.count;
    [out appendBytes:&count length:1];
    for (NSString *slot in slots) {
        uint8_t index = (uint8_t)[[slot substringFromIndex:18] intValue];
        [out appendBytes:&index length:1];
        NSArray *expected = cardNames(slot);
        for (NSUInteger i=0; i<expected.count; i++) {
            NSString *key = join(slot, expected[i]);
            NSString *file = join(folder, key);
            NSDictionary *info = attributes(file);
            if (!regular(info) || info.fileSize != cardSizes[i]) return fail(error, @"A card file changed.");
            NSData *data = [NSData dataWithContentsOfFile:file options:0 error:error];
            if (data.length != cardSizes[i] || ![checksum(data.bytes, data.length) isEqual:hashes[key]])
                return fail(error, @"A card file changed during export. Try again.");
            [out appendData:data];
        }
    }
    [out appendData:checksum(out.bytes, out.length)];
    return [out writeToFile:target options:NSDataWritingWithoutOverwriting error:error];
}
- (BOOL)exportCard:(NSDictionary *)backup to:(NSString *)target error:(NSError **)error {
    NSDictionary *hashes = [self checkedManifest:backup error:error];
    return hashes && writeCard(backup[@"path"], hashes, target, error);
}

// Publish only portable copies in a newly created private staging folder.
// The picker never receives a URL from Documents. A failed selection must
// not look like a complete export even if the last file failed.
- (NSArray<NSURL *> *)exportSaves:(NSArray<NSDictionary *> *)slots includeCard:(BOOL)card
                        toFolder:(NSURL *)folder reader:(SinnerSnapshotReader)read
                        progress:(NSProgress *)job error:(NSError **)error {
    if (job.cancelled) return nil;
    if ((!card && !slots.count) || !folder.isFileURL || !read) {
        fail(error, @"Choose at least one save to export.");
        return nil;
    }
    if (mkdir(folder.fileSystemRepresentation,0700)) {
        fail(error, @"Can’t create the export folder. Check available storage.");
        return nil;
    }
    NSMutableArray *copies = [NSMutableArray array];
    NSString *prefix = backupName(@"Sinner");
    job.totalUnitCount = slots.count + (card ? 1 : 0);
    NSDictionary *hashes = card ? scanCard(_card, NO, error) : nil;
    if (card && hashes && !job.cancelled) {
        NSURL *file = [folder URLByAppendingPathComponent:[prefix stringByAppendingPathExtension:@"sinnercard"]];
        if (writeCard(_card, hashes, file.path, error)) [copies addObject:file];
    }
    job.completedUnitCount = copies.count;
    if (!card || copies.count) {
        NSError *failure = nil;
        for (NSDictionary *item in slots) {
            if (job.cancelled) break;
            @autoreleasepool {
                if (item[@"archive"] || ![item[@"sizeOK"] boolValue] || ![self isCurrent:item]) {
                    fail(&failure, @"A selected save changed or has an unexpected size. Reopen the selection.");
                    break;
                }
                NSString *name = [NSString stringWithFormat:@"%@ Slot %@.ffxsnap", prefix, item[@"slot"]];
                NSURL *target = [folder URLByAppendingPathComponent:name];
                if (!copyChecked(item[@"path"], target.path, &failure)) break;
                uint8_t status = read(target.path);
                if ((status != SinnerLayoutOnly && status != SinnerChecksummed) || ![self isCurrent:item]) {
                    fail(&failure, [NSString stringWithFormat:@"Slot #%@ could not be verified. Check the file or unselect it.", item[@"slot"]]);
                    break;
                }
                [copies addObject:target];
                job.completedUnitCount = copies.count;
            }
        }
        if (failure && error) *error = failure;
    }
    BOOL complete = copies.count == slots.count + (card ? 1 : 0);
    if (complete && card && ![hashes isEqual:scanCard(_card, NO, NULL)])
        complete = fail(error, @"The card changed. Finish saving and try again.");
    if (complete && !job.cancelled) return copies.copy;
    [files() removeItemAtURL:folder error:NULL];
    return nil;
}

// Each picked file is independent. A failed or stopped batch leaves the
// earlier, successfully verified copies in new slots. Always account for
// unprocessed files separately from files which failed verification.
- (NSDictionary *)importSaves:(NSArray<NSURL *> *)urls reader:(SinnerSnapshotReader)read
                      progress:(NSProgress *)job {
    NSMutableArray *added = [NSMutableArray array], *failed = [NSMutableArray array];
    job.totalUnitCount = urls.count;
    for (NSURL *file in urls) {
        if (job.cancelled) break;
        @autoreleasepool {
            NSNumber *slot = nil;
            if (file.isFileURL && read) {
                slot = [self importSnapshot:file.path check:^BOOL(NSString *path) {
                    uint8_t status = read(path);
                    return status == SinnerLayoutOnly || status == SinnerChecksummed;
                } error:NULL];
            }
            if (slot) [added addObject:slot];
            else [failed addObject:cleanName(file.lastPathComponent) ?: @"Unknown file"];
            job.completedUnitCount = added.count + failed.count;
        }
    }
    return @{@"added":added.copy, @"failed":failed.copy,
             @"remaining":@(urls.count - added.count - failed.count)};
}


- (NSString *)importCard:(NSString *)source error:(NSError **)error {
    NSDictionary *info = attributes(source);
    NSUInteger header = sizeof cardHeader + 1, trailer = CC_SHA256_DIGEST_LENGTH;
    if (![source.pathExtension.lowercaseString isEqual:@"sinnercard"] || !regular(info) ||
        info.fileSize > header + 100 * cardRecordSize() + trailer || info.fileSize < header + cardRecordSize() + trailer) {
        fail(error, @"Choose a .sinnercard file exported from Sinner.");
        return nil;
    }
    NSData *data = [NSData dataWithContentsOfFile:source options:0 error:error];
    if (data.length != info.fileSize || !unchanged(info, attributes(source))) {
        fail(error, @"Could not read the full card backup.");
        return nil;
    }
    const uint8_t *p = data.bytes;
    NSUInteger count = p[header-1], body = data.length-trailer;
    if (memcmp(p, cardHeader, sizeof cardHeader) || body != header + count * cardRecordSize() ||
        memcmp(p+body, checksum(p, body).bytes, trailer)) {
        fail(error, @"The backup is incomplete, damaged or incompatible. No saves were changed.");
        return nil;
    }
    if (!ensure(self.backups, error)) return nil;
    NSString *stage = join(self.backups, [@"." stringByAppendingString:NSUUID.UUID.UUIDString]);
    if (![files() createDirectoryAtPath:stage withIntermediateDirectories:NO attributes:nil error:error]) return nil;
    NSMutableDictionary *hashes = [NSMutableDictionary dictionary];
    p += header;
    BOOL ok = YES;
    for (NSUInteger n=0; n<count && ok; n++) {
        uint8_t index = *p++;
        if (index > 99) { ok = NO; break; }
        NSString *slot = [NSString stringWithFormat:@"BESCES-50490FF0906%02u", index];
        NSString *folder = join(stage, slot);
        if (attributes(folder) || ![files() createDirectoryAtPath:folder withIntermediateDirectories:NO attributes:nil error:error]) {
            ok = NO;
            break;
        }
        NSArray *expected = cardNames(slot);
        for (NSUInteger i=0; i<expected.count; i++) {
            NSData *file = [NSData dataWithBytes:p length:cardSizes[i]];
            if (![file writeToFile:join(folder, expected[i]) options:NSDataWritingWithoutOverwriting error:error]) {
                ok = NO;
                break;
            }
            hashes[join(slot, expected[i])] = checksum(p, cardSizes[i]);
            p += cardSizes[i];
        }
    }
    NSString *name = backupName(@"Imported");
    if (!ok || ![hashes isEqual:scanCard(stage, NO, error)] || !writeReceipt(stage, @"Imported", hashes, error) ||
        ![hashes isEqual:record(join(stage, receiptName))[@"files"]] ||
        ![files() moveItemAtPath:stage toPath:join(self.backups, name) error:error]) {
        [files() removeItemAtPath:stage error:NULL];
        fail(error, @"The backup could not be verified. Check the file and available storage.");
        return nil;
    }
    return name;
}
@end
