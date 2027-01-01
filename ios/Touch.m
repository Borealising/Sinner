#import <UIKit/UIKit.h>
#import <GameController/GameController.h>
#import <CoreHaptics/CoreHaptics.h>
#import "TouchControls.h"

// A double-tap on a stick and its separate L3/R3 button can overlap.
extern void of_touch_input(void);
static SinnerTouchInput pad;
static uint16_t stickClicks;
static CGFloat outputAspect;
static uint8_t axes[4]={128,128,128,128};
static BOOL active[2], haptics;
static UIImpactFeedbackGenerator *feedback;
static void pulse(void) {
    if (haptics) [feedback impactOccurredWithIntensity:0.55];
}
uint16_t ios_buttons(void) { return SinnerTouchSample(&pad) | stickClicks; }
bool ios_sticks(uint8_t *out) {
    for(int i=0;i<2;i++) if(active[i]) memcpy(out+i*2,axes+i*2,2);
    return active[0] || active[1];
}
@interface ThumbZone : UIView
@property(nonatomic,strong) UILabel *knob;
@property(nonatomic,weak) UITouch *owner;
@end
@implementation ThumbZone
- (instancetype)initWithFrame:(CGRect)frame {
    if (!(self=[super initWithFrame:frame])) return nil;
    self.backgroundColor=[UIColor colorWithWhite:.05 alpha:.25];
    self.layer.borderWidth=1;
    self.layer.borderColor=[UIColor colorWithWhite:1 alpha:.45].CGColor;
    self.knob=[UILabel new];
    self.knob.textAlignment=NSTextAlignmentCenter;
    self.knob.textColor=UIColor.whiteColor;
    self.knob.backgroundColor=[UIColor colorWithWhite:.25 alpha:.70];
    self.knob.clipsToBounds=YES;
    [self addSubview:self.knob];
    return self;
}
- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat r=self.bounds.size.width/2;
    self.layer.cornerRadius=r;
    self.knob.bounds=CGRectMake(0,0,r,r);
    self.knob.layer.cornerRadius=r/2;
    if(!self.owner) self.knob.center=CGPointMake(r,r);
}
- (void)moveTo:(CGPoint)p {
    CGFloat r=self.bounds.size.width/2;
    if(r<=0) return;
    CGFloat x=p.x-r,y=p.y-r,dist=hypot(x,y);
    CGFloat gain=MIN(1,MAX(0,(dist/r-.1)/.75))/MAX(1,dist);
    x*=gain; y*=gain;
    self.knob.center=CGPointMake(r+x*r/2,r+y*r/2);
    active[self.tag]=YES;
    axes[2*self.tag]=lround(128+127*x);
    axes[2*self.tag+1]=lround(128+127*y);
}
- (void)reset {
    self.owner=nil;
    active[self.tag]=NO;
    axes[self.tag*2]=axes[self.tag*2+1]=128;
    stickClicks &= ~(1u<<(self.tag?1:2));
    self.knob.center=CGPointMake(CGRectGetMidX(self.bounds),CGRectGetMidY(self.bounds));
}
- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    of_touch_input();
    self.owner=touches.anyObject;
    if(self.owner.tapCount>=2) stickClicks|=1u<<(self.tag?1:2);
    pulse();
    [self moveTo:[self.owner locationInView:self]];
}
- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    if(self.owner) [self moveTo:[self.owner locationInView:self]];
}
- (void)touchesEnded:(NSSet *)touches withEvent:(UIEvent *)event { [self reset]; }
- (void)touchesCancelled:(NSSet *)touches withEvent:(UIEvent *)event { [self reset]; }
@end
static ThumbZone *zones[2];
static void updateCross(BOOL available);
void of_release_buttons(void) {
    pad=(SinnerTouchInput){0};
    stickClicks=0;
    updateCross(NO);
    for(int i=0;i<2;i++) [zones[i] reset];
}
void of_pad_settings(BOOL sticks,BOOL vibrate,CGFloat aspect) {
    if (aspect!=outputAspect) {
        outputAspect=aspect;
        [zones[0].superview setNeedsLayout];
    }
    haptics=vibrate && CHHapticEngine.capabilitiesForHardware.supportsHaptics;
    if(haptics && !feedback) feedback=[[UIImpactFeedbackGenerator alloc] initWithStyle:UIImpactFeedbackStyleLight];
    for(int i=0;i<2;i++) zones[i].hidden=!sticks;
    of_release_buttons();
}
@interface SinnerPadButton : UIButton
@property(nonatomic) BOOL actionAvailable;
@property(nonatomic,strong) UIImage *actionImage;
@end
@implementation SinnerPadButton
- (void)refreshBackground {
    if (self.highlighted) self.backgroundColor=[UIColor colorWithRed:0.10 green:0.42 blue:0.79 alpha:0.91];
    else if (self.actionAvailable) self.backgroundColor=[UIColor colorWithRed:0.025 green:0.105 blue:0.22 alpha:0.86];
    else self.backgroundColor=[UIColor colorWithWhite:0.06 alpha:0.45];
}
- (void)setHighlighted:(BOOL)value {
    [super setHighlighted:value];
    [self refreshBackground];
}
- (void)setActionAvailable:(BOOL)available {
    if (_actionAvailable==available) return;
    _actionAvailable=available;
    // A cue can change during a press. Keep the same button, frame and
    // tracking state so the finger that began the press still ends it.
    [UIView performWithoutAnimation:^{
        [self setTitle:available && self.actionImage ? nil : @"×" forState:UIControlStateNormal];
        [self setImage:available ? self.actionImage : nil forState:UIControlStateNormal];
        self.layer.borderWidth=available ? 2 : 1;
        self.layer.borderColor=(available ? [UIColor colorWithRed:0.45 green:0.77 blue:1 alpha:1]
                                          : [UIColor colorWithWhite:1 alpha:0.48]).CGColor;
        self.accessibilityValue=available ? @"Action available" : nil;
        [self refreshBackground];
    }];
}
@end

static __weak SinnerPadButton *crossButton;
static void updateCross(BOOL available) {
    SinnerPadButton *button=crossButton;
    button.actionAvailable=available && !button.superview.hidden && button.window!=nil;
}
// Called by the same main-thread SDL loop that reads ios_buttons().
void of_touch_action(bool available) { updateCross(available); }

@interface PadView : UIView
@property(nonatomic) CGSize controlSize;
@property(nonatomic) UIInterfaceOrientation controlOrientation;
@end
@implementation PadView
- (void)press:(UIButton *)b {
    of_touch_input();
    uint16_t bit=1u<<b.tag;
    if (!(pad.held & bit)) pulse();
    SinnerTouchDown(&pad,bit);
}
- (void)lift:(UIButton *)b { SinnerTouchUp(&pad,1u<<b.tag); }
- (void)cancelTouch:(UIButton *)b { SinnerTouchCancel(&pad,1u<<b.tag); }
- (void)reset:(NSNotification *)note { of_release_buttons(); }
- (instancetype)initWithFrame:(CGRect)frame {
    self = [super initWithFrame:frame];
    if (!self) return nil;
    self.multipleTouchEnabled = YES;
    self.autoresizingMask = UIViewAutoresizingFlexibleHeight | UIViewAutoresizingFlexibleWidth;
    NSArray *labels = @[@"Select", @"L3", @"R3", @"Start", @"▲", @"▶", @"▼", @"◀", @"L2", @"R2", @"L1", @"R1", @"△", @"○", @"×", @"□"];
    for (NSInteger i=0;i<16;i++) {
        SinnerPadButton *b = [[SinnerPadButton alloc] initWithFrame:CGRectZero];
        b.tag = i;
        b.accessibilityIdentifier=[@"touch." stringByAppendingString:labels[i]];
        [b setTitle:labels[i] forState:UIControlStateNormal];
        b.titleLabel.font = [UIFont systemFontOfSize:(i>=12?30:i>=4&&i<=7?21:15) weight:UIFontWeightSemibold];
        b.layer.borderWidth=1;
        b.layer.borderColor=[UIColor colorWithWhite:1 alpha:0.48].CGColor;
        if (i==SinnerCross) {
            crossButton=b;
            b.accessibilityLabel=@"Cross";
            b.accessibilityHint=@"Confirm or examine";
            b.accessibilityIdentifier=@"touch.cross";
            UIImageSymbolConfiguration *config=[UIImageSymbolConfiguration
                configurationWithPointSize:24 weight:UIImageSymbolWeightBold];
            b.actionImage=[UIImage systemImageNamed:@"xmark" withConfiguration:config];
            b.tintColor=UIColor.whiteColor;
        }
        b.highlighted=NO;
        [b addTarget:self action:@selector(press:) forControlEvents:UIControlEventTouchDown|UIControlEventTouchDragEnter];
        [b addTarget:self action:@selector(lift:) forControlEvents:UIControlEventTouchUpInside|UIControlEventTouchUpOutside];
        [b addTarget:self action:@selector(cancelTouch:) forControlEvents:UIControlEventTouchCancel|UIControlEventTouchDragExit];
        [self addSubview:b];
    }
    for(int i=0;i<2;i++) {
        ThumbZone *stick=[[ThumbZone alloc] initWithFrame:CGRectZero];
        zones[i]=stick; stick.tag=i; stick.knob.text=i?@"L":@"R";
        stick.accessibilityLabel=i?@"Left analog stick":@"Right analog stick";
        [self addSubview:stick];
    }
    [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(reset:) name:UIApplicationWillResignActiveNotification object:nil];
    return self;
}
- (void)syncPadGeometry {
    UIInterfaceOrientation orientation=self.window.windowScene.effectiveGeometry.interfaceOrientation;
    if (CGSizeEqualToSize(self.controlSize,self.bounds.size) && self.controlOrientation==orientation) return;
    self.controlSize=self.bounds.size;
    self.controlOrientation=orientation;
    of_release_buttons();
    for (UIButton *b in self.subviews) {
        if ([b isKindOfClass:UIButton.class] && b.tracking) [b cancelTrackingWithEvent:nil];
    }
}
- (void)layoutSubviews {
    [super layoutSubviews];
    [self syncPadGeometry];
    SinnerTouchFrames frames=SinnerMakeTouchFrames(self.bounds.size,
        UIEdgeInsetsInsetRect(self.bounds,self.safeAreaInsets),outputAspect);
    for (int i=0;i<2;i++) zones[i].frame=frames.sticks[i];
    for (SinnerPadButton *b in self.subviews) {
        if (![b isKindOfClass:SinnerPadButton.class]) continue;
        b.frame=frames.buttons[b.tag];
        b.layer.cornerRadius=b.bounds.size.height/2;
    }
}
@end


void of_pad_geometry_changed(UIWindowScene *scene) {
    PadView *view=(PadView *)zones[0].superview;
    if (view.window.windowScene==scene) [view syncPadGeometry];
}

UIView *of_pad(CGRect frame) { return [[PadView alloc] initWithFrame:frame]; }
