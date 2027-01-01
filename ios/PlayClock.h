#import <Foundation/Foundation.h>

// Foreground play measured against uptime. No disc data or game clock needed.
@interface SinnerPlayClock : NSObject
@property(nonatomic,readonly) NSTimeInterval session;
@property(nonatomic,readonly) NSTimeInterval total;
- (instancetype)initWithDefaults:(NSUserDefaults *)defaults;
- (void)tick:(NSTimeInterval)now playing:(BOOL)playing;
- (NSString *)summary;
@end
