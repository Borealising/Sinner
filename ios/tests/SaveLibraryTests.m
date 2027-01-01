#import "SaveLibrary.h"

static NSFileManager *fm;
static NSString *path(NSString *folder, NSString *name) {
    return [folder stringByAppendingPathComponent:name];
}
static void mkdirTest(NSString *folder) {
    assert([fm createDirectoryAtPath:folder withIntermediateDirectories:YES attributes:nil error:NULL]);
}
static void removeTest(NSString *file) {
    assert([fm removeItemAtPath:file error:NULL]);
}
static void writeTest(NSString *file, NSUInteger length, uint8_t value) {
    NSMutableData *data = [NSMutableData dataWithLength:length];
    if (length) ((uint8_t *)data.mutableBytes)[0] = value;
    assert([data writeToFile:file atomically:YES]);
}
static void testPublication(NSString *root) {
    mkdirTest(root);
    SinnerSaveLibrary *lib=[[SinnerSaveLibrary alloc] initWithStates:root card:path(root,@"card")];
    NSString *file=path(root,@"state_1.ffxsnap"), *temporary=path(root,@".snapshot-1.new");
    writeTest(temporary,100,1);
    writeTest(file,128,2); // Files raced slot selection
    NSString *thumb=path(root,@"state_1.ppm");
    writeTest(thumb,32,6);
    assert([lib publishSnapshot:temporary to:file replacing:nil]!=0);
    assert([[NSData dataWithContentsOfFile:file] length]==128);
    NSDictionary *entry=[lib slots:SinnerNewest].firstObject;
    assert([lib edit:entry name:@"Keeper" favorite:NO locked:YES error:NULL]);
    assert([lib publishSnapshot:temporary to:file replacing:entry]!=0);
    entry=[lib slots:SinnerNewest].firstObject;
    assert([lib publishSnapshot:temporary to:file replacing:entry]!=0);
    assert([lib edit:entry name:@"Keeper" favorite:NO locked:NO error:NULL]);
    entry=[lib slots:SinnerNewest].firstObject;
    assert([lib archive:entry remove:NO error:NULL]);
    assert([NSFileManager.defaultManager fileExistsAtPath:thumb]);
    assert([lib publishSnapshot:temporary to:file replacing:entry]==0);
    assert(![NSFileManager.defaultManager fileExistsAtPath:thumb]);
    NSString *previous=[lib.recovered.firstObject[@"path"] stringByDeletingLastPathComponent];
    assert([[NSData dataWithContentsOfFile:path(previous,@"save.ppm")] length]==32);
    assert([[NSData dataWithContentsOfFile:file] length]==100);
    assert([lib verifyCopy:lib.recovered.firstObject error:NULL]);
    assert([[NSData dataWithContentsOfFile:lib.recovered.firstObject[@"path"]] length]==128);
    writeTest(temporary,101,3);
    assert([lib publishSnapshot:temporary to:file replacing:entry]!=0);
    assert([lib publishSnapshot:temporary to:path(root,@"state_2.ffxsnap") replacing:nil]==0);
    writeTest(temporary,90,4);
    writeTest(path(root,@"state_3.ppm"),10,1);
    assert([lib publishSnapshot:temporary to:path(root,@"state_3.ffxsnap") replacing:nil]!=0);
    assert([lib publishSnapshot:temporary to:path(root,@"unrelated") replacing:nil]!=0);
    NSString *cwd=NSFileManager.defaultManager.currentDirectoryPath;
    assert([NSFileManager.defaultManager changeCurrentDirectoryPath:root.stringByDeletingLastPathComponent]);
    NSString *folder=root.lastPathComponent;
    SinnerSaveLibrary *relative=[[SinnerSaveLibrary alloc] initWithStates:folder card:@"card"];
    assert([relative publishSnapshot:path(folder,temporary.lastPathComponent)
                                  to:@"other/state_4.ffxsnap" replacing:nil]!=0);
    assert([relative publishSnapshot:path(folder,temporary.lastPathComponent)
                                  to:path(folder,@"state_4.ffxsnap") replacing:nil]==0);
    assert([NSFileManager.defaultManager changeCurrentDirectoryPath:cwd]);
    assert([[NSData dataWithContentsOfFile:path(root,@"state_4.ffxsnap")] length]==90);
}
static void testSlots(SinnerSaveLibrary *lib) {
    NSString *root = lib.directory;
    assert(![lib slots:SinnerNewest].count);
    mkdirTest(root);
    NSString *original = path(root, @"state_2.ffxsnap");
    writeTest(original, 150, 1);
    writeTest(path(root, @"state_2.ppm"), 10, 2);
    writeTest(path(root, @"quick.ffxsnap"), 10, 3);
    writeTest(path(root, @"state_05.ffxsnap"), 10, 4);
    writeTest(path(root, @"state_4.ffxsnap.bak"), 10, 5);
    writeTest(path(root, @"state_20.sinner.plist"), 20, 6);
    assert([fm createSymbolicLinkAtPath:path(root, @"state_55.ffxsnap") withDestinationPath:original error:NULL]);
    assert([fm setAttributes:@{NSFileModificationDate:[NSDate dateWithTimeIntervalSince1970:100]}
              ofItemAtPath:original error:NULL]);
    assert([lib slots:SinnerNewest].count == 2);
    assert([[lib slots:SinnerOldest].firstObject[@"slot"] isEqual:@2]);
    assert([[lib slots:SinnerSlotNumber].firstObject[@"slot"] isEqual:@0]);
    assert([lib slots:SinnerFavorites].count == 0);

    NSDictionary *entry = [lib slots:SinnerOldest].firstObject;
    assert(![entry[@"sizeOK"] boolValue]);
    assert([lib edit:entry name:@"  Spare\nsave  " favorite:YES locked:YES error:NULL]);
    assert(![lib isCurrent:entry]);
    assert(![lib edit:entry name:@"stale" favorite:NO locked:NO error:NULL]);
    entry = [lib slots:SinnerFavorites].firstObject;
    assert([entry[@"name"] isEqual:@"Spare save"]);
    assert(![lib archive:entry remove:NO error:NULL]);
    assert(![lib archive:entry remove:YES error:NULL]);
    assert(!lib.recovered.count);
    NSNumber *duplicate = [lib duplicate:entry error:NULL];
    assert(duplicate && duplicate.integerValue > 55);
    assert([lib slots:SinnerFavorites].count == 2);
    NSDictionary *second = [lib slots:SinnerSlotNumber].lastObject;
    assert(![second[@"locked"] boolValue] && [fm contentsEqualAtPath:original andPath:second[@"path"]]);
    assert([lib edit:entry name:entry[@"name"] favorite:YES locked:NO error:NULL]);
    entry = [lib slots:SinnerSlotNumber][1];
    assert([lib archive:entry remove:NO error:NULL]);
    assert([lib isCurrent:entry] && lib.recovered.count == 1);
    assert([lib archive:entry remove:YES error:NULL]);
    assert(![lib isCurrent:entry] && lib.recovered.count == 2);
    assert(![fm fileExistsAtPath:path(root, @"state_2.ppm")]);
    assert(![fm fileExistsAtPath:path(root, @"state_2.sinner.plist")]);
    assert(![lib archive:entry remove:YES error:NULL]);
    NSDictionary *recovery = lib.recovered.firstObject;
    assert([lib verifyCopy:recovery error:NULL]);
    NSNumber *restored = [lib duplicate:recovery error:NULL];
    assert(restored && restored.integerValue > duplicate.integerValue);
    assert(lib.recovered.count == 2);
    assert([fm contentsEqualAtPath:second[@"path"] andPath:[lib slots:SinnerSlotNumber].lastObject[@"path"]]);
    assert([fm fileExistsAtPath:path(root, [NSString stringWithFormat:@"state_%@.ppm", restored])]);
    NSString *extra = path([recovery[@"path"] stringByDeletingLastPathComponent], @"someone-elses-file");
    writeTest(extra, 10, 1);
    assert(![lib discard:recovery error:NULL] && [fm fileExistsAtPath:extra]);
    removeTest(extra);
    assert([lib discard:recovery error:NULL] && lib.recovered.count == 1);
    assert(![lib discard:recovery error:NULL]);
    recovery = lib.recovered.firstObject;
    writeTest(recovery[@"path"], 150, 2);
    assert(![lib isCurrent:recovery]);
    assert(![lib duplicate:lib.recovered.firstObject error:NULL]);
    assert(![lib discard:lib.recovered.firstObject error:NULL]);
    assert([fm fileExistsAtPath:recovery[@"path"]]);

    // No archive can be made when another file occupies Recovery.
    assert([fm moveItemAtPath:path(root, @"Recovery") toPath:path(root, @"old") error:NULL]);
    writeTest(path(root, @"Recovery"), 4, 0);
    assert(![lib archive:second remove:YES error:NULL] && [lib isCurrent:second]);
    writeTest([[second[@"path"] stringByDeletingPathExtension] stringByAppendingPathExtension:@"sinner.plist"], 5, 0);
    assert([[lib slots:SinnerSlotNumber][1][@"locked"] boolValue]);
    assert(![lib archive:[lib slots:SinnerSlotNumber][1] remove:YES error:NULL]);
    writeTest(second[@"path"], 150, 1);
    assert(![lib isCurrent:second]);
}

static NSString *const slot = @"BESCES-50490FF090600";
static NSString *cardFile(NSString *folder) { return path(path(folder, slot), slot); }
static void fakeCard(NSString *folder) {
    mkdirTest(path(folder, slot));
    writeTest(cardFile(folder), 25848, 11);
    writeTest(path(path(folder, slot), @"icon.sys"), 964, 22);
    writeTest(path(path(folder, slot), @"01090600.ico"), 33688, 33);
}
static NSUInteger countKind(SinnerSaveLibrary *lib, NSString *kind) {
    NSUInteger n = 0;
    for (NSDictionary *backup in lib.cardBackups) if ([backup[@"kind"] isEqual:kind]) n++;
    return n;
}
static void testCard(SinnerSaveLibrary *lib) {
    NSString *live = lib.card;
    assert(![lib backupCard:NO error:NULL] && !lib.cardBackups.count);
    fakeCard(live);
    assert([lib.cardSummary[@"slots"] isEqual:@1]);
    NSString *name = [lib backupCard:NO error:NULL];
    assert(name.length && lib.cardBackups.count == 1);
    NSDictionary *manual = lib.cardBackups.firstObject;
    assert([manual[@"kind"] isEqual:@"Manual"] && [lib verifyCard:manual error:NULL]);
    assert([lib backupCard:YES error:NULL].length);
    assert([[lib backupCard:YES error:NULL] isEqual:@""]);
    for (int i = 0; i < 5; i++) {
        writeTest(cardFile(live), 25848, i + 1);
        assert([lib backupCard:YES error:NULL].length);
    }
    assert(countKind(lib, @"Manual") == 1 && countKind(lib, @"Automatic") == 3);
    assert([lib restoreCard:manual error:NULL].length);
    assert([fm contentsEqualAtPath:cardFile(live) andPath:cardFile(manual[@"path"])]);
    assert(![fm fileExistsAtPath:path(live, @"Sinner-card.plist")]);
    NSDictionary *before = lib.cardBackups.firstObject;
    assert([before[@"kind"] isEqual:@"Before restore"] && [lib verifyCard:before error:NULL]);
    assert([lib restoreCard:before error:NULL].length);
    assert([fm contentsEqualAtPath:cardFile(live) andPath:cardFile(before[@"path"])]);
    writeTest(cardFile(manual[@"path"]), 25848, 12); // same length, different contents
    assert(![lib verifyCard:manual error:NULL] && ![lib discardCard:manual error:NULL]);
    assert(![lib restoreCard:manual error:NULL]);
    assert([fm contentsEqualAtPath:cardFile(live) andPath:cardFile(before[@"path"])]);

    NSString *backups = [manual[@"path"] stringByDeletingLastPathComponent];
    NSString *legacy = path(backups, @"2026-09-25 15-10-00");
    fakeCard(legacy);
    NSDictionary *old = nil;
    for (NSDictionary *item in lib.cardBackups) if ([item[@"legacy"] boolValue]) old = item;
    assert(old && [lib verifyCard:old error:NULL] && ![lib discardCard:old error:NULL]);
    removeTest(live);
    assert([[lib restoreCard:old error:NULL] isEqual:@""]);
    assert([fm contentsEqualAtPath:cardFile(live) andPath:cardFile(legacy)]);
    removeTest(live);
    mkdirTest(live);
    assert([[lib restoreCard:old error:NULL] isEqual:@""]);
    removeTest(cardFile(live));
    assert(![lib backupCard:NO error:NULL]);
    NSString *protected = [lib restoreCard:old error:NULL];
    assert(protected.length && [fm fileExistsAtPath:path(path(path(backups, protected), slot), @"icon.sys")]);
    assert([lib discardCard:before error:NULL] && ![lib restoreCard:before error:NULL]);
    removeTest(cardFile(legacy));
    assert([fm createSymbolicLinkAtPath:cardFile(legacy) withDestinationPath:cardFile(live) error:NULL]);
    assert(![lib verifyCard:old error:NULL] && ![lib restoreCard:old error:NULL]);
    removeTest(cardFile(legacy));
    assert([fm linkItemAtPath:cardFile(live) toPath:cardFile(legacy) error:NULL]);
    assert(![lib verifyCard:old error:NULL] && ![lib backupCard:NO error:NULL]);
    removeTest(cardFile(legacy));
    writeTest(cardFile(legacy), 25847, 1);
    assert(![lib restoreCard:old error:NULL]);
    writeTest(path(live, @"extra"), 4, 0);
    assert(![lib backupCard:YES error:NULL]);
    assert([fm fileExistsAtPath:cardFile(live)]);
}
static void testSelectiveRestore(NSString *root) {
    SinnerSaveLibrary *lib=[[SinnerSaveLibrary alloc] initWithStates:path(root,@"states") card:path(root,@"card")];
    fakeCard(lib.card);
    NSString *second=@"BESCES-50490FF090601";
    NSString *other=path(lib.card,second);
    mkdirTest(other);
    writeTest(path(other,second),25848,112);
    writeTest(path(other,@"icon.sys"),964,113);
    writeTest(path(other,@"01090601.ico"),33688,114);
    assert([lib backupCard:NO error:NULL].length);
    NSDictionary *manual=lib.cardBackups.firstObject;
    NSArray *identical=[lib slotsInBackup:manual error:NULL];
    assert(identical.count==2 && [identical[0][@"number"] isEqual:@1]);
    assert([identical[1][@"state"] isEqual:@"Identical"]);
    assert(![lib restoreCard:manual selecting:identical[0] error:NULL]);
    removeTest(path(lib.card,slot));
    NSArray *compare=[lib slotsInBackup:manual error:NULL];
    assert([compare[0][@"state"] isEqual:@"Add"]);
    writeTest(path(other,second),25848,117);
    assert(![lib restoreCard:manual selecting:compare[0] error:NULL]); // live card advanced
    assert(lib.cardBackups.count==1 && ![fm fileExistsAtPath:cardFile(lib.card)]);
    NSArray *newer=[lib slotsInBackup:manual error:NULL];
    assert([newer[1][@"state"] isEqual:@"Replace"]);
    assert([lib restoreCard:manual selecting:newer[0] error:NULL].length);
    assert([fm contentsEqualAtPath:cardFile(lib.card) andPath:cardFile(manual[@"path"])]);
    assert([fm contentsEqualAtPath:path(other,second) andPath:path(path(lib.cardBackups.firstObject[@"path"],second),second)]);
    assert(![fm contentsEqualAtPath:path(other,second) andPath:path(path(manual[@"path"],second),second)]);
    assert([lib verifyCard:lib.cardBackups.firstObject error:NULL]);
    assert(![lib restoreCard:manual selecting:newer[1] error:NULL]); // previous selection invalidated
    NSDictionary *choice=[lib slotsInBackup:manual error:NULL][1];
    assert([lib restoreCard:manual selecting:choice error:NULL].length);
    assert([fm contentsEqualAtPath:path(other,second) andPath:path(path(manual[@"path"],second),second)]);
    assert(countKind(lib,@"Before restore")==2);
    writeTest(path(other,@"foreign-file"),1,0);
    assert(![lib slotsInBackup:manual error:NULL]);
    assert(![lib restoreCard:manual selecting:choice error:NULL]);
    assert([fm fileExistsAtPath:path(other,@"foreign-file")]);
    removeTest(lib.card);
    NSDictionary *missing=[lib slotsInBackup:manual error:NULL][1];
    assert([[lib restoreCard:manual selecting:missing error:NULL] isEqual:@""]);
    assert([fm fileExistsAtPath:path(other,second)] && ![fm fileExistsAtPath:cardFile(lib.card)]);
    assert([lib.cardSummary[@"slots"] isEqual:@1]);
    writeTest(cardFile(manual[@"path"]),25848,81);
    assert(![lib slotsInBackup:manual error:NULL]);
}
static void testExchange(NSString *root) {
    // Export a copy and import it into an empty installation. It must not
    // create a live card until the player explicitly restores the backup.
    SinnerSaveLibrary *src = [[SinnerSaveLibrary alloc] initWithStates:path(root, @"states") card:path(root, @"card")];
    fakeCard(src.card);
    assert([src backupCard:NO error:NULL].length);
    NSString *file = path(root, @"export.sinnercard");
    assert([src exportCard:src.cardBackups.firstObject to:file error:NULL]);
    assert(![src exportCard:src.cardBackups.firstObject to:file error:NULL]);
    NSString *fresh = path(root, @"other");
    mkdirTest(fresh);
    SinnerSaveLibrary *dest = [[SinnerSaveLibrary alloc] initWithStates:path(fresh, @"states") card:path(fresh, @"card")];
    assert([dest importCard:file error:NULL].length);
    assert(![fm fileExistsAtPath:dest.card]);
    NSDictionary *backup = dest.cardBackups.firstObject;
    assert([dest verifyCard:backup error:NULL] && [backup[@"kind"] isEqual:@"Imported"]);
    assert([[dest restoreCard:backup error:NULL] isEqual:@""]);
    assert([fm contentsEqualAtPath:src.card andPath:dest.card]);
    NSMutableData *corrupt = [NSMutableData dataWithContentsOfFile:file];
    ((uint8_t *)corrupt.mutableBytes)[18] ^= 1;
    assert([corrupt writeToFile:file atomically:YES]);
    assert(![dest importCard:file error:NULL]);
    corrupt.length -= 1;
    assert([corrupt writeToFile:file atomically:YES]);
    assert(![dest importCard:file error:NULL]);
    writeTest(file, 0, 0);
    assert(![dest importCard:file error:NULL]);
    assert(dest.cardBackups.count == 1 && [fm contentsEqualAtPath:src.card andPath:dest.card]);

    mkdirTest(src.directory);
    NSString *slotFile = path(src.directory, @"state_3.ffxsnap");
    assert([fm createFileAtPath:slotFile contents:nil attributes:nil]);
    NSFileHandle *handle = [NSFileHandle fileHandleForWritingAtPath:slotFile];
    assert(handle && [handle truncateAtOffset:32ull<<20 error:NULL]);
    [handle closeFile];
    NSString *outside = path(root, @"copy.ffxsnap");
    assert([src exportSnapshot:[src slots:SinnerNewest].firstObject to:outside error:NULL]);
    assert([fm contentsEqualAtPath:slotFile andPath:outside]);
    assert(![dest importSnapshot:outside check:^BOOL(NSString *copy){ return ![fm fileExistsAtPath:copy]; } error:NULL]);
    assert([dest slots:SinnerNewest].count == 0);
    BOOL (^check)(NSString *) = ^BOOL(NSString *copy){
        return ![copy isEqual:outside] && [fm contentsEqualAtPath:slotFile andPath:copy];
    };
    assert([[dest importSnapshot:outside check:check error:NULL] isEqual:@1]);
    assert([[dest importSnapshot:outside check:check error:NULL] isEqual:@2]);
    writeTest(path(dest.directory, @"state_4294967294.sinner.plist"), 4, 7);
    assert([[dest importSnapshot:outside check:check error:NULL] isEqual:@3]);
    assert([dest slots:SinnerNewest].count == 3);
    writeTest(outside, 5, 7);
    assert(![dest importSnapshot:outside check:check error:NULL] && [dest slots:SinnerNewest].count == 3);
}
int main(int argc, const char **argv) {
    @autoreleasepool {
        assert(argc == 2);
        fm = NSFileManager.defaultManager;
        NSString *root = path([NSString stringWithUTF8String:argv[1]], NSUUID.UUID.UUIDString);
        SinnerSaveLibrary *lib = [[SinnerSaveLibrary alloc] initWithStates:path(root, @"states")
                                                                    card:path(root, @"memcard0")];
        testPublication(path(root, @"publish"));
        testSlots(lib);
        testCard(lib);
        testSelectiveRestore(path(root, @"selective"));
        testExchange(path(root, @"exchange"));
        puts("Save and recovery tests passed");
    }
    return 0;
}
