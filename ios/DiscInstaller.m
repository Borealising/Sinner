#import "DiscInstaller.h"
#import <CommonCrypto/CommonDigest.h>
#import <errno.h>
#import <fcntl.h>
#import <sys/clonefile.h>
#import <sys/stat.h>
#import <unistd.h>

static const size_t blockSize = 2 * 1024 * 1024;
static NSString *const stopped = @"Setup stopped. Your original file and saves are safe.";
static NSString *const badCopy = @"Can’t use this partial copy. Discard it to start a new import.";
static NSString *const badDisc = @"This copy doesn’t match the English PAL disc (SCES_504.90). Check the edition and dump.";
static NSString *const noMemory = @"Not enough memory. Close other apps and try again.";
static NSString *const readFailed = @"Reading stopped early. Make the file available locally in Files and try again.";

static BOOL sameFile(struct stat a, struct stat b) {
    return a.st_dev == b.st_dev && a.st_ino == b.st_ino;
}

static BOOL unchanged(struct stat a, struct stat b) {
    return sameFile(a, b) && a.st_size == b.st_size &&
           a.st_mtimespec.tv_sec == b.st_mtimespec.tv_sec &&
           a.st_mtimespec.tv_nsec == b.st_mtimespec.tv_nsec &&
           a.st_ctimespec.tv_sec == b.st_ctimespec.tv_sec &&
           a.st_ctimespec.tv_nsec == b.st_ctimespec.tv_nsec;
}

// Handle short reads, including a file provider returning only part of a block.
static BOOL readBlock(int fd, void *buffer, size_t size, int64_t offset) {
    for (size_t n = 0; n < size;) {
        ssize_t count = pread(fd, (char *)buffer + n, size - n, offset + n);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return NO;
        n += count;
    }
    return YES;
}

static void report(SinnerDiscUpdate update, SinnerDiscPhase phase, int64_t done, int64_t total, int *last) {
    int percent = (int)(100 * done / total);
    if (percent == *last && done != total) return;
    *last = percent;
    update(phase, done, total);
}

@implementation SinnerDiscInstaller {
    NSURL *_partial;
    struct stat _verified;
    NSProgress *_ready;
}

- (instancetype)initWithFolder:(NSURL *)folder {
    if ((self = [super init])) {
        _installed = [folder URLByAppendingPathComponent:@"english-pal.iso"];
        _partial = [folder URLByAppendingPathComponent:@"import.partial"];
    }
    return self;
}

- (int64_t)length { return 4598169600LL; }
- (NSString *)expectedSHA256 { return @"fc4af9f66dbd14bbbf33d14c29e65eb3da10e85b1e514caccf57ded1d8362864"; }

- (int64_t)availableBytes {
    NSNumber *space = nil;
    [_partial.URLByDeletingLastPathComponent getResourceValue:&space
        forKey:NSURLVolumeAvailableCapacityForImportantUsageKey error:NULL];
    return space ? space.longLongValue : INT64_MAX;
}

- (int64_t)partialBytes {
    struct stat info;
    if (lstat(_partial.fileSystemRepresentation, &info)) return errno == ENOENT ? 0 : -1;
    return S_ISREG(info.st_mode) && info.st_nlink == 1 ? info.st_size : -1;
}

- (NSString *)discardPartial {
    _ready = nil;
    // unlink never follows a link or descends into a directory.
    if (unlink(_partial.fileSystemRepresentation) && errno != ENOENT)
        return @"Couldn’t discard the unfinished copy. Check storage and try again.";
    return nil;
}

// Compare the entire prefix before appending. No bookmarks or provider paths
// survive a pause. A different image cannot silently take over the existing job.
- (NSString *)copy:(int)source into:(int)destination from:(int64_t)prefix
           progress:(NSProgress *)job update:(SinnerDiscUpdate)update {
    int64_t length = self.length;
    void *buffer = malloc(blockSize);
    void *saved = prefix ? malloc(blockSize) : NULL;
    NSString *problem = (!buffer || (prefix && !saved)) ? noMemory : nil;
    int last = -1;
    for (int64_t pos = 0; pos < length && !job.cancelled && !problem;) {
        BOOL compare = pos < prefix;
        if (pos == prefix) last = -1;
        int64_t end = compare ? prefix : length;
        size_t count = (size_t)MIN((int64_t)blockSize, end - pos);
        if (!readBlock(source, buffer, count, pos)) {
            problem = readFailed;
            break;
        }
        if (compare) {
            if (!readBlock(destination, saved, count, pos) || memcmp(buffer, saved, count)) {
                problem = @"The selected ISO differs from the unfinished copy. Choose the original ISO or discard the copy and start over.";
                break;
            }
        } else {
            for (size_t n = 0; n < count && !job.cancelled;) {
                ssize_t wrote = write(destination, (char *)buffer + n, count - n);
                if (wrote < 0 && errno == EINTR) continue;
                if (wrote <= 0) {
                    problem = @"Copying stopped. Check free space, then choose the same ISO to resume.";
                    break;
                }
                n += wrote;
            }
        }
        pos += count;
        if (!problem && !job.cancelled)
            report(update, compare ? SinnerComparingPrefix : SinnerCopyingDisc, pos, end, &last);
    }
    free(saved);
    free(buffer);
    return job.cancelled ? stopped : problem;
}

- (NSString *)copyFrom:(NSURL *)input allowClone:(BOOL)clone
              progress:(NSProgress *)job update:(SinnerDiscUpdate)update {
    int64_t prefix = self.partialBytes;
    if (prefix < 0 || prefix > self.length) return badCopy;
    if (prefix == self.length) return nil;
    if (!input) return @"Choose the same ISO in Files to continue copying.";
    int source = open(input.fileSystemRepresentation, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
    if (source < 0) return readFailed;
    struct stat info, stage;
    NSString *problem = nil;
    int destination = -1;
    if (fstat(source, &info) || !S_ISREG(info.st_mode) || info.st_size != self.length) {
        problem = @"Choose an uncompressed English Europe/Australia PAL ISO (SCES_504.90, 4,598,169,600 bytes).";
    } else if (!prefix && clone &&
               fclonefileat(source, AT_FDCWD, _partial.fileSystemRepresentation, CLONE_NOOWNERCOPY) == 0) {
        // The upgrade path can share space with Documents/game.iso.
    } else if (self.availableBytes < self.length - prefix) {
        NSString *space = [NSByteCountFormatter stringFromByteCount:self.length - prefix
                                                        countStyle:NSByteCountFormatterCountStyleFile];
        problem = [NSString stringWithFormat:@"Sinner needs %@ of free space to finish copying. Free up storage and try again.", space];
    } else {
        int flags = O_RDWR | O_APPEND | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK;
        if (lstat(_partial.fileSystemRepresentation, &stage) && errno == ENOENT) flags |= O_CREAT | O_EXCL;
        destination = open(_partial.fileSystemRepresentation, flags, 0600);
        if (destination < 0 || fstat(destination, &stage) || !S_ISREG(stage.st_mode) ||
            stage.st_nlink != 1 || stage.st_size != prefix || sameFile(info, stage)) {
            problem = @"Can’t open a private copy. Check storage or discard the unfinished import.";
        } else {
            problem = [self copy:source into:destination from:prefix progress:job update:update];
            if (!problem && (fstat(source, &stage) || !unchanged(info, stage)))
                problem = @"The selected ISO changed. Check the copy again before playing.";
        }
    }
    if (destination >= 0 && close(destination) && !problem)
        problem = @"Couldn’t finish copying. Check available storage and try again.";
    close(source);
    return job.cancelled ? stopped : problem;
}

// Hash the actual private bytes, including after a clone or a resumed copy.
// A successful check is valid for one specific job and unchanged file only.
- (NSString *)check:(NSURL *)url staging:(BOOL)staging
           progress:(NSProgress *)job update:(SinnerDiscUpdate)update {
    _ready = nil;
    if (job.cancelled) return stopped;
    // A private APFS clone can inherit a read-only mode from Documents.
    int fd = open(url.fileSystemRepresentation, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
    if (fd < 0) return @"Can’t open the local game. Try again or import the disc from Files.";
    struct stat before, after;
    int64_t length = self.length;
    NSString *problem = nil;
    if (fstat(fd, &before) || !S_ISREG(before.st_mode) || before.st_size != length ||
        (staging && before.st_nlink != 1))
        problem = staging ? badCopy : @"The installed disc is incomplete. Choose your ISO in Files to replace it.";
    if (!problem && staging && fsync(fd)) problem = @"The copy could not be saved. Check available storage.";
    void *buffer = malloc(blockSize);
    if (!buffer) problem = noMemory;
    CC_SHA256_CTX hash;
    CC_SHA256_Init(&hash);
    int last = -1;
    for (int64_t pos = 0; pos < length && !job.cancelled && !problem;) {
        size_t count = (size_t)MIN((int64_t)blockSize, length - pos);
        if (!readBlock(fd, buffer, count, pos)) {
            problem = readFailed;
            break;
        }
        CC_SHA256_Update(&hash, buffer, (CC_LONG)count);
        pos += count;
        report(update, SinnerCheckingDisc, pos, length, &last);
    }
    free(buffer);
    if (!problem && (fstat(fd, &after) || !unchanged(before, after)))
        problem = @"The local copy changed. Check it again before playing.";
    if (close(fd) && !problem) problem = @"Couldn’t close the local copy. Check available storage.";
    if (job.cancelled) return stopped;
    if (problem) return problem;
    unsigned char digest[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(digest, &hash);
    NSMutableString *hex = [NSMutableString string];
    for (size_t i = 0; i < sizeof digest; i++) [hex appendFormat:@"%02x", digest[i]];
    struct stat current;
    if (lstat(url.fileSystemRepresentation, &current) || !unchanged(before, current))
        return @"The local copy changed. Check it again before playing.";
    if (![hex isEqualToString:self.expectedSHA256]) {
        if (staging) [self discardPartial];
        return badDisc;
    }
    if (staging) {
        _verified = current;
        _ready = job;
    }
    return nil;
}

- (NSString *)stageFrom:(NSURL *)input allowClone:(BOOL)clone
               progress:(NSProgress *)job update:(SinnerDiscUpdate)update {
    _ready = nil;
    if (job.cancelled) return stopped;
    NSString *problem = [self copyFrom:input allowClone:clone progress:job update:update];
    if (problem) return problem;
    return [self check:_partial staging:YES progress:job update:update];
}

- (NSString *)checkInstalled:(NSProgress *)job update:(SinnerDiscUpdate)update {
    return [self check:self.installed staging:NO progress:job update:update];
}

- (NSString *)commit:(NSProgress *)job {
    BOOL valid = _ready && _ready == job;
    _ready = nil;
    struct stat current;
    if (job.cancelled) return stopped;
    if (!valid || lstat(_partial.fileSystemRepresentation, &current) || !unchanged(current, _verified))
        return @"The local copy needs to be checked again before installing.";
    if (rename(_partial.fileSystemRepresentation, self.installed.fileSystemRepresentation))
        return @"Couldn’t install the verified copy. Check available storage and try again.";
    return nil;
}
@end
