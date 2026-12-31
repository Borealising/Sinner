#import <UIKit/UIKit.h>

// The host translates controller layouts to PS2 button positions.
typedef NS_OPTIONS(uint16_t, SinnerPad) {
    PadSelect = 1 << 0, PadStart = 1 << 3,
    PadUp = 1 << 4, PadRight = 1 << 5, PadDown = 1 << 6, PadLeft = 1 << 7,
    PadL1 = 1 << 10, PadR1 = 1 << 11, PadTriangle = 1 << 12,
    PadCircle = 1 << 13, PadCross = 1 << 14,
};

// Each page remembers its position across edits and pushes. The touch
// controls themselves are the navigation targets, in their reading order.
@interface GlassFocus : NSObject
- (instancetype)initWithScroll:(UIScrollView *)scroll body:(UIStackView *)body;
- (void)bind:(UIButton *)button action:(void (^)(NSInteger direction))handler;
- (void)beginRebuild;
- (void)refresh:(BOOL)visible;
- (void)handle:(SinnerPad)command;
@property(nonatomic,copy) NSString *identifier;
@end
