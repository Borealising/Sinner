#import "DiscInstaller.h"
#import <CommonCrypto/CommonDigest.h>
#import <unistd.h>
#import <sys/stat.h>

// Small, deliberately unaligned synthetic file. No alternative digest or
// test entry point is compiled into the app.
@interface TestDisc : SinnerDiscInstaller
@property(nonatomic) int64_t space;
@end
static NSData *image;
@implementation TestDisc
- (int64_t)length { return (int64_t)image.length; }
- (int64_t)availableBytes { return self.space; }
- (NSString *)expectedSHA256 {
    unsigned char bytes[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(image.bytes, (CC_LONG)image.length, bytes);
    NSMutableString *value = [NSMutableString string];
    for (size_t i = 0; i < sizeof bytes; i++) [value appendFormat:@"%02x", bytes[i]];
    return value;
}
@end

static NSProgress *job(void) { return [NSProgress discreteProgressWithTotalUnitCount:1]; }
static SinnerDiscUpdate update = ^(SinnerDiscPhase phase, int64_t done, int64_t total) {
    assert(phase <= SinnerCheckingDisc && done > 0 && done <= total);
};
static void same(NSURL *url, NSData *expected) {
    assert([[NSData dataWithContentsOfURL:url] isEqual:expected]);
}
int main(int argc, char **argv) {
    @autoreleasepool {
        assert(argc == 2);
        NSURL *folder = [NSURL fileURLWithPath:@(argv[1]) isDirectory:YES];
        NSURL *input = [folder URLByAppendingPathComponent:@"original"];
        NSURL *other = [folder URLByAppendingPathComponent:@"other"];
        NSURL *partial = [folder URLByAppendingPathComponent:@"import.partial"];
        NSMutableData *bytes = [NSMutableData dataWithLength:6 * 1024 * 1024 + 37];
        for (NSUInteger i = 0; i < bytes.length; i++) ((uint8_t *)bytes.mutableBytes)[i] = i % 251;
        image = [bytes copy];
        ((uint8_t *)bytes.mutableBytes)[34] ^= 0xff;
        NSData *wrong = bytes;
        NSData *old = [@"previous" dataUsingEncoding:NSUTF8StringEncoding];
        TestDisc *disc = [[TestDisc alloc] initWithFolder:folder];
        assert([old writeToURL:disc.installed atomically:YES]);
        assert([old writeToURL:other atomically:YES]);
        assert([image writeToURL:input atomically:YES]);

        NSProgress *p = job();
        assert([disc checkInstalled:p update:update]);
        assert([disc stageFrom:other allowClone:NO progress:p update:update]); // short
        disc.space = disc.length - 1;
        assert([disc stageFrom:input allowClone:NO progress:p update:update]);
        assert(disc.partialBytes == 0 && [disc commit:p]);
        disc.space++;
        assert([disc stageFrom:input allowClone:NO progress:p update:^(SinnerDiscPhase phase, int64_t done, int64_t total) {
            update(phase, done, total);
            assert(phase == SinnerCopyingDisc);
            [p cancel];
        }]);
        assert(disc.partialBytes > 0 && disc.partialBytes < disc.length);
        assert([disc commit:p]);
        same(disc.installed,old);
        // Simulate termination in the middle of a write and a cold launch.
        int64_t prefix = disc.partialBytes - 19;
        assert(!truncate(partial.fileSystemRepresentation,prefix));
        disc = [[TestDisc alloc] initWithFolder:folder];
        disc.space = disc.length - prefix;
        assert([wrong writeToURL:other atomically:YES]);
        assert([disc stageFrom:other allowClone:NO progress:job() update:update]);
        assert(disc.partialBytes == prefix);
        same(partial,[image subdataWithRange:NSMakeRange(0,prefix)]);
        __block int64_t matched = 0, copied = 0;
        NSProgress *second = job();
        assert([disc stageFrom:input allowClone:YES progress:second update:^(SinnerDiscPhase phase, int64_t done, int64_t total) {
            update(phase,done,total);
            if (phase == SinnerComparingPrefix) matched = done;
            if (phase == SinnerCopyingDisc) copied = done - prefix;
            if (phase == SinnerCheckingDisc) [second cancel];
        }]);
        assert(matched == prefix && copied == disc.space && disc.partialBytes == disc.length);
        same(disc.installed,old);
        assert([disc commit:second]);
        p = job();
        assert(![disc stageFrom:nil allowClone:NO progress:p update:update]);
        [p cancel];
        assert([disc commit:p]); // late cancellation before rename
        same(disc.installed,old);
        p = job();
        assert(![disc stageFrom:nil allowClone:NO progress:p update:update]);
        assert([wrong writeToURL:partial atomically:YES]);
        assert([disc commit:p]); // replaced after verification
        same(disc.installed,old);
        assert([disc stageFrom:nil allowClone:NO progress:job() update:update]);
        assert(disc.partialBytes == 0);
        disc.space = disc.length;
        assert([disc stageFrom:other allowClone:NO progress:job() update:update]); // same length, wrong hash
        assert(disc.partialBytes == 0);
        same(disc.installed,old);
        assert(!symlink(other.fileSystemRepresentation,partial.fileSystemRepresentation));
        assert([disc stageFrom:input allowClone:NO progress:job() update:update]);
        assert(![disc discardPartial]);
        same(other,wrong);
        assert(!link(other.fileSystemRepresentation,partial.fileSystemRepresentation));
        assert([disc stageFrom:input allowClone:NO progress:job() update:update]);
        assert(![disc discardPartial]);
        same(other,wrong);

        p = job();
        assert(!chmod(input.fileSystemRepresentation,0400));
        assert(![disc stageFrom:input allowClone:YES progress:p update:update]);
        assert(!chmod(partial.fileSystemRepresentation,0400));
        assert([disc commit:job()]); // wrong job
        assert([disc commit:p]); // token consumed
        same(disc.installed,old);
        p = job();
        assert(![disc stageFrom:nil allowClone:NO progress:p update:update]);
        assert(![disc commit:p] && [disc commit:p]);
        same(disc.installed,image);
        same(input,image);
        assert(![disc checkInstalled:job() update:update]);
        assert([disc stageFrom:other allowClone:NO progress:job() update:update]);
        same(disc.installed,image);
        same(other,wrong);
        puts("Disc setup: pause, resume, mismatches, low space, links, cancellation and verified replacement passed.");
    }
    return 0;
}
