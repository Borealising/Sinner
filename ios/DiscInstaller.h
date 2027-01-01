#import <Foundation/Foundation.h>

// The only two files setup owns are adjacent in private Application Support.
// A cancelled copy is never playable. Start a new job to verify it again.
typedef NS_ENUM(NSInteger, SinnerDiscPhase) {
    SinnerComparingPrefix, SinnerCopyingDisc, SinnerCheckingDisc
};
typedef void (^SinnerDiscUpdate)(SinnerDiscPhase phase, int64_t completed, int64_t total);

@interface SinnerDiscInstaller : NSObject
@property(nonatomic, readonly) NSURL *installed;
@property(nonatomic, readonly) int64_t length;
@property(nonatomic, readonly) int64_t partialBytes;
- (instancetype)initWithFolder:(NSURL *)folder;
- (NSString *)discardPartial;

// Serialize jobs. Call on the setup worker while the source is coordinated.
// nil input means recheck a complete private copy after an interruption.
- (NSString *)stageFrom:(NSURL *)input allowClone:(BOOL)clone
               progress:(NSProgress *)job update:(SinnerDiscUpdate)update;
- (NSString *)checkInstalled:(NSProgress *)job update:(SinnerDiscUpdate)update;
// On the main queue after the final cancellation check, before launching SDL.
- (NSString *)commit:(NSProgress *)job;
@end
