#import <GameController/GameController.h>
#import <CoreHaptics/CoreHaptics.h>
#import <UIKit/UIKit.h>
#import "GlassPage.h"
#import "GraphicsProfiles.h"
#import "PlayClock.h"
#import <os/proc.h>
#import "ButtonPrompts.h"
#import "SaveLibrary.h"
#import "SaveFolders.h"
#import "TouchControls.h"

static UIView *surface, *padView;
static UIButton *gear, *reveal;
static BOOL playing, sheetReady, measuring, cardBusy, canMeasure;
static __weak UINavigationController *sheet;
static __weak UILabel *measureLabel;
static NSString *measurement;
static __weak UIButton *measureButton;
static NSUInteger revealToken;
static int request, result;
static uint32_t selectedSlot;
static NSDictionary *pendingReplace;
static NSUInteger saveGeneration;
// A confirmed replacement belongs to one write. The background writer
// takes it under the same lock as the main-thread picker, without holding
// that lock across file operations or dispatching back to a paused UI.
static void permitReplacement(NSDictionary *item) {
    @synchronized (SinnerSaveLibrary.class) { pendingReplace=item; }
}
int sinner_publish_snapshot(const char *source, const char *destination) {
    @autoreleasepool {
        NSDictionary *item;
        @synchronized (SinnerSaveLibrary.class) {
            item=pendingReplace;
            pendingReplace=nil;
        }
        return [SinnerSaveLibrary.current publishSnapshot:@(source) to:@(destination) replacing:item];
    }
}
static NSString *selectedImport;
static NSString *releaseStatus;
static __weak UILabel *releaseLabel;
static __weak UIButton *releaseCheck;
static BOOL checkingRelease;
extern bool of_resolution_fallback(void);
uint32_t of_selected_slot(void) { return selectedSlot; }
const char *of_selected_import(void) { return selectedImport.UTF8String; }
static void refreshFocus(void);
// iPad builds have their own releases. The desktop updater uses curl and
// cannot install an iPad app. Only fetch the public tag when requested.
static void checkRelease(void) {
    if (checkingRelease) return;
    checkingRelease=YES;
    releaseStatus=@"Checking GitHub…";
    releaseLabel.text=releaseStatus;
    releaseCheck.enabled=NO;
    NSURL *url=[NSURL URLWithString:@"https://api.github.com/repos/Borealising/Sinner/releases?per_page=1"];
    NSURLSessionConfiguration *config=NSURLSessionConfiguration.ephemeralSessionConfiguration;
    config.timeoutIntervalForResource=12;
    config.HTTPShouldSetCookies=NO;
    NSURLSession *session=[NSURLSession sessionWithConfiguration:config];
    [[session dataTaskWithURL:url completionHandler:^(NSData *data,NSURLResponse *response,NSError *error){
        id releases=nil;
        if (!error && [response isKindOfClass:NSHTTPURLResponse.class] &&
            [(NSHTTPURLResponse *)response statusCode]==200 && data.length>0 && data.length<1024*1024)
            releases=[NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
        id entry=[releases isKindOfClass:NSArray.class]?[releases firstObject]:nil;
        id tag=[entry isKindOfClass:NSDictionary.class]?entry[@"tag_name"]:nil;
        BOOL found=[tag isKindOfClass:NSString.class] && [tag hasPrefix:@"v"] && [tag length]<64;
        dispatch_async(dispatch_get_main_queue(),^{
            checkingRelease=NO;
            releaseStatus=found?[NSString stringWithFormat:@"Latest public build on GitHub · %@",tag]:@"Could not check GitHub. Try again later.";
            releaseLabel.text=releaseStatus;
            releaseCheck.enabled=YES;
            refreshFocus();
        });
    }] resume];
    [session finishTasksAndInvalidate];
}
#if SINNER_PORTABLE
#define PLAYER_NAME @"Sinner"
#else
#define PLAYER_NAME @"OpenFayth"
#endif
#if SINNER_PORTABLE
static __weak UILabel *launchStatus;
static __weak UIProgressView *launchProgress;
static NSString *shaderStep;
static float shaderProgress;
static __weak UIButton *playButton, *quickButton, *continueButton, *recentButton;
static enum { Preparing, Prepared, GraphicsWarning, GraphicsFailed } launchState;
static NSString *buildStatus(void) {
    switch (launchState) {
        case Preparing: return shaderStep ?: @"English PAL  ·  Preparing Metal shaders…";
        case Prepared: return of_resolution_fallback()?@"English PAL  ·  Ready with graphics reduced to 1×":@"English PAL  ·  Game and Metal shaders ready";
        case GraphicsWarning: return @"Metal reported a setup error. Check session.log in Files if graphics look wrong.";
        case GraphicsFailed: return @"Graphics setup failed. Close and reopen Sinner. Details are in session.log in Files.";
    }
}
static BOOL canStart(void) {
    return launchState == Prepared || launchState == GraphicsWarning;
}
static void updateLaunchActions(void) {
    launchStatus.text = buildStatus();
    launchProgress.progress = shaderProgress;
    launchProgress.hidden = launchState != Preparing;
    playButton.enabled = quickButton.enabled = continueButton.enabled = recentButton.enabled = canStart();
    refreshFocus();
}
#endif

// The startup sheet may open before or after the renderer reports its result.
void of_shader_step(uint32_t completed, uint32_t total, const char *title) {
#if SINNER_PORTABLE
    if (!total || completed >= total || !title) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (launchState != Preparing) return;
        shaderStep = [NSString stringWithFormat:@"Metal  ·  %u of %u  ·  %@…", completed+1, total, @(title)];
        shaderProgress = (float)completed/total;
        launchStatus.text = shaderStep;
        launchProgress.progress = shaderProgress;
    });
#endif
}

void of_shaders_prepared(uint32_t errors) {
#if SINNER_PORTABLE
    dispatch_async(dispatch_get_main_queue(), ^{
        launchState = errors ? GraphicsWarning : Prepared;
        updateLaunchActions();
    });
#endif
}

void of_shaders_failed(void) {
#if SINNER_PORTABLE
    dispatch_async(dispatch_get_main_queue(), ^{
        launchState = GraphicsFailed;
        updateLaunchActions();
    });
#endif
}

static NSString *changes;
extern void of_release_buttons(void);
static UIColor *aqua(void) { return [UIColor colorWithRed:.35 green:.92 blue:.84 alpha:1]; }
static UIButtonConfiguration *style(BOOL primary) {
    UIButtonConfiguration *c;
    if (@available(iOS 26.0,*)) {
        c = primary ? UIButtonConfiguration.prominentGlassButtonConfiguration : UIButtonConfiguration.glassButtonConfiguration;
    } else {
        c = primary ? UIButtonConfiguration.filledButtonConfiguration : UIButtonConfiguration.tintedButtonConfiguration;
    }
    if (primary) { c.baseBackgroundColor=[UIColor colorWithRed:.025 green:.41 blue:.37 alpha:1]; c.baseForegroundColor=UIColor.whiteColor; }
    c.imagePadding=8;
    c.cornerStyle=UIButtonConfigurationCornerStyleCapsule;
    return c;
}
static UIButton *button(NSString *title,NSString *symbol,BOOL primary,void(^handler)(void)) {
    UIButtonConfiguration *c=style(primary);
    c.title=title; if (symbol) c.image=[UIImage systemImageNamed:symbol];
    UIButton *b=[UIButton buttonWithConfiguration:c primaryAction:[UIAction actionWithHandler:^(UIAction *a){handler();}]];
    b.accessibilityIdentifier=title;
    [b.heightAnchor constraintGreaterThanOrEqualToConstant:46].active=YES;
    return b;
}
static UILabel *label(NSString *text,UIFontTextStyle size,UIColor *color) {
    UILabel *l=[UILabel new]; l.text=text; l.font=[UIFont preferredFontForTextStyle:size];
    l.textColor=color; l.numberOfLines=0; l.adjustsFontForContentSizeCategory=YES;
    return l;
}
static UIStackView *stack(NSArray *items,BOOL vertical) {
    UIStackView *s=[[UIStackView alloc] initWithArrangedSubviews:items];
    s.axis=vertical?UILayoutConstraintAxisVertical:UILayoutConstraintAxisHorizontal;
    s.spacing=10;
    if (!vertical) s.alignment=UIStackViewAlignmentCenter;
    return s;
}
static void pin(UIView *v,UILayoutGuide *g,CGFloat inset) {
    v.translatesAutoresizingMaskIntoConstraints=NO;
    [NSLayoutConstraint activateConstraints:@[
        [v.topAnchor constraintEqualToAnchor:g.topAnchor constant:inset],
        [v.bottomAnchor constraintEqualToAnchor:g.bottomAnchor constant:-inset],
        [v.leadingAnchor constraintEqualToAnchor:g.leadingAnchor constant:inset],
        [v.trailingAnchor constraintEqualToAnchor:g.trailingAnchor constant:-inset]]];
}
static UIView *group(UIStackView *row) {
    if (@available(iOS 26.0,*)) {
        UIGlassContainerEffect *effect=[UIGlassContainerEffect new]; effect.spacing=8;
        UIVisualEffectView *v=[[UIVisualEffectView alloc] initWithEffect:effect];
        [v.contentView addSubview:row]; v.contentView.layoutMargins=UIEdgeInsetsZero;
        v.contentView.insetsLayoutMarginsFromSafeArea=NO;
        pin(row,v.contentView.layoutMarginsGuide,0);
        return v;
    }
    return row;
}
// The renderer is the authority for pixel aspect, exact scale and FSR input.
extern uint32_t of_render_width(uint16_t rows,bool wide,bool ten);
extern uint16_t of_fsr_source(uint16_t rows);
extern void of_reset_auto(void);
extern bool sinner_custom_font(void);
static NSArray *fontOptions(NSArray *builtIn, id custom) {
    return sinner_custom_font() ? [builtIn arrayByAddingObject:custom] : builtIn;
}
uint64_t sinner_available_memory(void) { return os_proc_available_memory(); }
static NSString *sizeLabel(NSInteger h, BOOL wide, BOOL ten) {
    return [NSString stringWithFormat:@"%u × %ld",of_render_width((uint16_t)h,wide,ten),(long)h];
}
static NSString *percent(NSNumber *v) { return [v.stringValue stringByAppendingString:@"%"]; }
extern void of_pad_settings(BOOL sticks,BOOL vibrate,CGFloat aspect);
extern void sinner_extra_audio_buffer(bool extra);
#include <stdatomic.h>
static _Atomic(bool) nativeText;
bool of_native_text(void) { return atomic_load(&nativeText); }
static _Atomic(uint8_t) displayFilter;
uint8_t of_filter(void) { return atomic_load(&displayFilter); }
static _Atomic uint8_t requestedSync, activeSync;
uint8_t of_sync_policy(void) { return atomic_load(&requestedSync); }
void of_active_sync(uint8_t mode) { atomic_store(&activeSync,mode); }
extern bool of_spatial_available(void);
static NSArray *deviceKeys(void) {
    return @[@"hideButtons",@"padOpacity",@"showSticks",@"hapticTouch",@"hideGamepad",@"hideKeyboard",@"autoScale",@"displayFilter",@"displaySync",@"retinaOutput",@"nativeText",@"extraAudioBuffer",@"checkSinnerReleases",@"autoCardBackup"];
}
static BOOL automatic,retinaOutput;
// SDL installs the Metal view as the window's root. Its frame can still be
// portrait after a landscape launch. Repair the view itself, so the drawable,
// the pause button and touch input all share the same coordinate space.
void of_sync_window(UIWindowScene *scene) {
    UIWindow *window=surface.window;
    if (!scene || window.windowScene!=scene || window.rootViewController.viewIfLoaded!=surface) return;
    if (!surface.superview || !CGAffineTransformIsIdentity(surface.transform)) return;
    CGRect bounds=window.bounds;
    if (CGRectIsEmpty(bounds)) return;
    CGRect frame=[window convertRect:bounds toView:surface.superview];
    if (!CGRectEqualToRect(surface.frame,frame)) {
        surface.frame=frame;
        [surface setNeedsLayout];
        [surface layoutIfNeeded];
    }
    fprintf(stderr,"DISPLAY window %.0fx%.0f Metal %.0fx%.0f\n",
            bounds.size.width,bounds.size.height,surface.bounds.size.width,surface.bounds.size.height);
}

// The game runs on the main thread. A late SDL keyboard or fullscreen
// update can also change the view outside the scene delegate callbacks.
void of_window(int *w,int *h) {
    UIWindow *window=surface.window;
    if(!window) return;
    if (!CGSizeEqualToSize(surface.bounds.size,window.bounds.size))
        of_sync_window(window.windowScene);
    CGFloat scale=retinaOutput?window.windowScene.screen.scale:1;
    int width=(int)lround(surface.bounds.size.width*scale),height=(int)lround(surface.bounds.size.height*scale);
    if(width>0 && height>0) {
        static int lastW,lastH;
        if(width!=lastW || height!=lastH) {
            fprintf(stderr,"View %dx%d (SDL %dx%d)\n",width,height,*w,*h);
            lastW=width; lastH=height;
        }
        *w=width; *h=height;
    }
}
// SDL's UIKit keyboard disconnect only removes its change handler. Clear the
// held keys as well as shortcuts queued while UIKit was handling the sheet.
extern void SDL_ResetKeyboard(void);
extern void SDL_FlushEvent(uint32_t);
static void resetKeyboard(void) {
    SDL_ResetKeyboard();
    SDL_FlushEvent(0x300); // SDL_KEYDOWN
}
// SDL pumps the main run loop. A missed display callback never blocks it.
extern void of_display_tick(double age);
@interface SinnerDisplayClock : NSObject
@end
@implementation SinnerDisplayClock
+ (void)tick:(CADisplayLink *)link {
    double period=link.targetTimestamp-link.timestamp;
    of_display_tick(fabs(period-1./60)<.0005 ? CACurrentMediaTime()-link.timestamp : -1);
}
@end
void of_track_display(bool enabled) {
    if (of_sync_policy()==2) enabled=false;
    static CADisplayLink *link;
    if (enabled) {
        UIWindowScene *scene=surface.window.windowScene;
        enabled=scene && playing && scene.activationState==UISceneActivationStateForegroundActive;
    }
    if (enabled && !link) {
        link=[CADisplayLink displayLinkWithTarget:SinnerDisplayClock.class selector:@selector(tick:)];
        link.preferredFrameRateRange=CAFrameRateRangeMake(60,60,60);
        [link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
    } else if (!enabled && link) {
        [link invalidate];
        link=nil;
        of_display_tick(-1);
    }
}
// The hit target is a sibling of the touch pad. It stays reachable with
// touch buttons off. Visibility never controls timing or interruption handling.
static void hidePauseIcon(void) {
    revealToken++;
    gear.hidden=YES;
    reveal.hidden=!playing;
}
static void revealPauseIcon(void) {
    if (!playing || request) return;
    NSUInteger token=++revealToken;
    gear.hidden=NO;
    UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification,gear);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,3*NSEC_PER_SEC),dispatch_get_main_queue(),^{
        if (token==revealToken) hidePauseIcon();
    });
}
static SinnerPlayClock *playClock;
void sinner_playtime_tick(bool inGame) {
    UIScene *scene=surface.window.windowScene;
    BOOL active=inGame && playing && scene && scene.activationState==UISceneActivationStateForegroundActive;
    [playClock tick:CACurrentMediaTime() playing:active];
}
static void observePlaytime(void) {
    if (playClock) return;
    playClock=[[SinnerPlayClock alloc] initWithDefaults:NSUserDefaults.standardUserDefaults];
    for (NSString *name in @[UIApplicationWillResignActiveNotification,UISceneWillDeactivateNotification,
                             UIApplicationDidEnterBackgroundNotification,UIApplicationWillTerminateNotification]) {
        [NSNotificationCenter.defaultCenter addObserverForName:name object:nil queue:NSOperationQueue.mainQueue
            usingBlock:^(NSNotification *event) {
                if (![event.object isKindOfClass:UIScene.class] || event.object==surface.window.windowScene)
                    sinner_playtime_tick(false);
            }];
    }
}
void of_pause(void) {
    of_track_display(false);
    of_release_buttons();
    if(surface) resetKeyboard();
    if(surface && playing && !request) {
        request=2;
        hidePauseIcon();
    }
}
// A disabled controller must stop using the previous frame's reduced size.
int32_t of_auto_heat(void) {
    return automatic ? (int32_t)NSProcessInfo.processInfo.thermalState : -1;
}
UIButton *SinnerAction(NSString *title, NSString *icon, NSString *key, BOOL primary, void(^tap)(void)) {
    UIButton *action=button(title,icon,primary,tap);
    if (key) action.accessibilityIdentifier=key;
    return action;
}
UIStackView *SinnerPair(UIView *left, UIView *right) { return stack(@[left,right],NO); }

static bool gamepadAvailable;
static SinnerController controllerLayout;
static _Atomic(uint64_t) promptKey;
static _Atomic(const char *) pauseButton;
static uint16_t lastButtons;
static BOOL stickActive, touchPrompts;
static void publishPrompts(void) {
    SinnerController c=SinnerPromptLayout(controllerLayout);
    uint64_t key=gamepadAvailable && !touchPrompts?SinnerPromptKey(c):0;
    // A legacy gamepad has a real Start button. Bit 44 asks the renderer
    // to keep that specific graphic while remapping the rest of the pad.
    if (key && strcmp(SinnerStartButton(c.prompts),"Start")==0) key|=UINT64_C(1)<<44;
    atomic_store(&pauseButton,key?SinnerPauseButton(c.prompts):"");
    atomic_store(&promptKey,key);
}
uint64_t of_prompt_key(void) { return atomic_load(&promptKey); }
const char *of_pause_button(void) { return atomic_load(&pauseButton)?:""; }
void of_touch_input(void) {
    if (gamepadAvailable && !touchPrompts) { touchPrompts=YES; publishPrompts(); }
}
static void padInput(void) {
    if (touchPrompts) { touchPrompts=NO; publishPrompts(); }
}
static BOOL showFocus(void) { return gamepadAvailable || GCKeyboard.coalescedKeyboard!=nil; }
// The SDL loop, menu and lifecycle updates all run on the main thread.
// Never apply these conversions to the on-screen buttons or keyboard.
uint16_t of_game_buttons(uint16_t raw) {
    if (raw&~lastButtons) padInput();
    lastButtons=raw;
    return SinnerGameButtons(&controllerLayout,raw);
}
uint8_t of_stick_axis(int16_t value) { return SinnerAxis(&controllerLayout,value); }
void of_stick_layout(uint8_t *axes) {
    // Ignore drift and a held stick when the player switches to touch.
    BOOL moved=NO;
    for (int i=0;i<4;i++) moved|=abs((int)axes[i]-128)>18;
    if (moved && !stickActive) padInput();
    stickActive=moved;
    SinnerSticks(&controllerLayout,axes);
}
int16_t of_trigger_threshold(void) { return controllerLayout.trigger; }
uint8_t of_menu_repeat(void) { return controllerLayout.repeat; }
uint8_t of_vibration_strength(void) { return controllerLayout.vibration; }
uint8_t of_vibration_test(void) {
    if (!sheetReady) return 0;
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    uint8_t value=page.pendingVibration;
    if (value) page.pendingVibration=0;
    return value;
}
void of_vibration_result(bool sent) {
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    page.vibrationStatus.text=sent?@"Test pulse sent.":@"No vibration available. Connect a compatible controller.";
    UIAccessibilityPostNotification(UIAccessibilityAnnouncementNotification,page.vibrationStatus.text);
}
bool of_controller_testing(void) {
    return sheetReady && ((FaythOptions *)sheet.topViewController).meter!=nil;
}
void of_controller_sample(uint16_t raw,const int16_t *axes) {
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    [page.meter sample:raw axes:axes];
}
static void loadActiveLayout(void) {
    SinnerLayoutDraft *saved=[[SinnerLayoutDraft alloc] initWithDefaults:NSUserDefaults.standardUserDefaults];
    controllerLayout=SinnerLayout([saved layoutForFamily:SinnerAttachedFamily()]);
}
static void updatePadVisibility(void) {
    NSUserDefaults *d=NSUserDefaults.standardUserDefaults;
    BOOL hidden=[d boolForKey:@"hideButtons"] ||
        ([d boolForKey:@"hideGamepad"] && gamepadAvailable) ||
        ([d boolForKey:@"hideKeyboard"] && GCKeyboard.coalescedKeyboard!=nil);
    if (hidden && !padView.hidden) of_release_buttons();
    padView.hidden=hidden || !playing;
}
// Only hide touch controls once the game has actually opened a controller.
void of_active_gamepad(void *handle) {
    BOOL pause=gamepadAvailable && !handle && playing && controllerLayout.pauseOnDisconnect;
    gamepadAvailable=handle!=NULL;
    lastButtons=0;
    stickActive=touchPrompts=NO;
    SinnerAttachPrompts(handle);
    loadActiveLayout();
    publishPrompts();
    updatePadVisibility();
    if (pause) of_pause();
    [UIMenuSystem.mainSystem setNeedsRebuild];
    // Rebuild only pages that refer to a physical controller. File
    // operations, text entry and confirmation pages keep their state.
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    page.pendingVibration=0;
    [page.layouts activate:SinnerAttachedFamily() values:page.values];
    if (page.isViewLoaded && (page.page==2 || page.page==5 || page.page==7 || page.controllerPage))
        [page render];
    refreshFocus();
}
static void padPrefs(NSDictionary *values) {
    NSUserDefaults *d=NSUserDefaults.standardUserDefaults;
    updatePadVisibility();
    loadActiveLayout();
    publishPrompts();
    BOOL wide=[values[@"widescreen"] boolValue] && ![values[@"expand_y"] boolValue];
    CGFloat aspect=wide?([values[@"wide_ten"] boolValue]?16.0/10:16.0/9):4.0/3;
    of_pad_settings([d boolForKey:@"showSticks"],[d boolForKey:@"hapticTouch"],aspect);
    NSInteger sync=[d integerForKey:@"displaySync"];
    atomic_store(&requestedSync,sync>=0 && sync<=2?sync:0);
    NSInteger filter=[d integerForKey:@"displayFilter"];
    if (filter==5 && !of_spatial_available()) filter=0;
    atomic_store(&displayFilter,filter>=0 && filter<=5?filter:0);
    atomic_store(&nativeText,[d boolForKey:@"nativeText"]);
    retinaOutput=[d boolForKey:@"retinaOutput"];
    sinner_extra_audio_buffer([d boolForKey:@"extraAudioBuffer"]);
    automatic=[d boolForKey:@"autoScale"];
    if(!automatic) of_reset_auto();
    padView.alpha=[d objectForKey:@"padOpacity"]?[d integerForKey:@"padOpacity"]/100.:1;
}

// Bit positions match the runtime controller mask. Select opens the sheet.
extern bool sinner_shortcut_conflict(uint16_t a, uint16_t b);
static NSString *buttonSummary(uint16_t mask, NSDictionary *settings) {
    SinnerController layout=SinnerPromptLayout(SinnerLayout(settings));
    NSArray *physical=SinnerPhysicalNames(layout.prompts);
    NSMutableArray *names=[NSMutableArray array];
    for (NSUInteger i=0;i<10;i++) {
        if (mask & SinnerButtonBit(i)) [names addObject:physical[SinnerSourceButton(layout,i)]];
    }
    return [names componentsJoinedByString:@" + "];
}


static NSString *pauseHint(void) {
    NSString *hint=gamepadAvailable?
        [NSString stringWithFormat:@"Press %@ on your controller to open or resume Glass. ",@(SinnerPauseButton(SinnerPromptLayout(controllerLayout).prompts))]:@"";
    return [NSString stringWithFormat:@"Changes apply on Play or Resume. %@Tap the top center of the screen to reveal the pause button.",hint];
}

static void refreshFocus(void) {
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    if (!page.isViewLoaded) return;
    if (page.controllerHint) page.controllerHint.text=pauseHint();
    page.legend.hidden=!showFocus();
    if (!page.meter) {
        if (!gamepadAvailable && GCKeyboard.coalescedKeyboard) {
            page.legend.text=@"↑↓ Move    ←→ Adjust    Return Choose    Esc Back";
            page.legend.accessibilityLabel=page.legend.text;
        } else SinnerSetLegend(page.legend,controllerLayout,page.page==5);
    }
    [page.view setNeedsLayout];
    [page.focus refresh:showFocus()];
}
void of_pad_command(uint16_t pressed) {
    if (SinnerStorageBusy()) {
        if (SinnerMenuButtons(&controllerLayout,pressed) & (PadCircle|PadSelect)) SinnerCancelSaveJob();
        return;
    }
    if (!sheetReady || measuring || result || sheet.transitionCoordinator ||
        sheet.presentedViewController || sheet.isBeingDismissed ||
        surface.window.windowScene.activationState!=UISceneActivationStateForegroundActive) return;
    FaythOptions *page=(FaythOptions *)sheet.topViewController;
    if (page.viewIfLoaded.window && !page.transitionCoordinator && !page.presentedViewController) {
        padInput();
        [page controller:SinnerMenuButtons(&controllerLayout,pressed)];
    }
}
// Keep only a local, purpose-built graphics summary. A settings file or
// session log can contain file names and other private details.
bool of_write_measurement(const char *report) {
    if (!report) return false;
    NSFileManager *fm=NSFileManager.defaultManager;
    NSString *path=[fm.currentDirectoryPath stringByAppendingPathComponent:@"speed_test.txt"];
    NSDictionary *info=[fm attributesOfItemAtPath:path error:NULL];
    if (info && (![info.fileType isEqual:NSFileTypeRegular] || [info[NSFileReferenceCount] intValue]!=1)) return false;
    NSString *version=[NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleShortVersionString"];
    NSString *body=[NSString stringWithFormat:@"Sinner %@ · Graphics test\n%@",version,@(report)];
    return [body writeToFile:path atomically:YES encoding:NSUTF8StringEncoding error:NULL];
}
void of_show_measurement(const char *text) {
    result=0;
    measuring=NO;
    measurement=@(text);
    measureLabel.text=measurement;
    measureButton.enabled=canMeasure;
    sheet.topViewController.navigationItem.hidesBackButton=NO;
    sheet.topViewController.navigationItem.rightBarButtonItem.enabled=YES;
    refreshFocus();
}

@implementation FaythOptions
- (void)viewDidLoad {
    [super viewDidLoad];
    self.title = _panelTitle ?: @[_mode==1?PLAYER_NAME:@"Paused",@"Graphics",@"Controls & Display",@"Audio & Language",@"Gameplay",_editingBinding[1]?:@"Buttons",@"Quick Load",@"Button Shortcuts",@"Celestial Weapon Sigils"][_page];
    self.view.backgroundColor=UIColor.clearColor;
    if (@available(iOS 26.0,*)) {} else self.view.backgroundColor=[UIColor colorWithRed:.025 green:.10 blue:.16 alpha:1];
    self.view.tintColor=aqua();
    if (_page) {
        self.navigationItem.rightBarButtonItem=[[UIBarButtonItem alloc] initWithTitle:@"Done" style:UIBarButtonItemStyleDone target:self action:@selector(done)];
    } else {
        self.navigationItem.rightBarButtonItem=[[UIBarButtonItem alloc] initWithTitle:@"Revert" style:UIBarButtonItemStylePlain target:self action:@selector(revert)];
    }
    _scroll=[UIScrollView new];
    _legend=label(@"",UIFontTextStyleFootnote,aqua());
    SinnerSetLegend(_legend,controllerLayout,_page==5);
    _legend.textAlignment=NSTextAlignmentCenter;
    _legend.hidden=!showFocus();
    [_legend setContentHuggingPriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisVertical];
    [_legend setContentCompressionResistancePriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisVertical];
    UIStackView *layout=stack(@[_scroll,_legend],YES);
    layout.layoutMarginsRelativeArrangement=YES;
    layout.insetsLayoutMarginsFromSafeArea=NO;
    layout.directionalLayoutMargins=NSDirectionalEdgeInsetsMake(0,0,12,0);
    [self.view addSubview:layout]; pin(layout,self.view.safeAreaLayoutGuide,0);
    _scroll.contentInsetAdjustmentBehavior=UIScrollViewContentInsetAdjustmentNever;
    _body=stack(@[],YES); _body.spacing=14;
    [_scroll addSubview:_body]; pin(_body,_scroll.contentLayoutGuide,18);
    [_body.widthAnchor constraintEqualToAnchor:_scroll.frameLayoutGuide.widthAnchor constant:-36].active=YES;
    _focus=[[GlassFocus alloc] initWithScroll:_scroll body:_body];
    _limit=20;
    [self render];
}
- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    [_focus refresh:showFocus()];
}
- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    refreshFocus();
}
- (BOOL)canBecomeFirstResponder { return YES; }
- (NSArray<UIKeyCommand *> *)keyCommands {
    // SDL already delivers controller navigation to the sheet. A second
    // UIKit Back event must not dismiss the next page or resume the game.
    if (gamepadAvailable && !GCKeyboard.coalescedKeyboard) return @[];
    NSMutableArray *commands=[NSMutableArray array];
    for (NSString *key in @[UIKeyInputEscape,UIKeyInputUpArrow,UIKeyInputDownArrow,UIKeyInputLeftArrow,UIKeyInputRightArrow,@"\r"]) {
        UIKeyCommand *cmd=[UIKeyCommand keyCommandWithInput:key modifierFlags:0 action:@selector(key:)];
        cmd.wantsPriorityOverSystemBehavior=YES;
        [commands addObject:cmd];
    }
    return commands;
}
- (void)key:(UIKeyCommand *)cmd {
    if (SinnerStorageBusy()) {
        if ([cmd.input isEqual:UIKeyInputEscape]) SinnerCancelSaveJob();
        return;
    }
    if (!sheetReady || measuring || result || sheet.transitionCoordinator ||
        sheet.presentedViewController || sheet.topViewController!=self || self.presentedViewController) return;
    if (gamepadAvailable && !GCKeyboard.coalescedKeyboard) return;
    if ([cmd.input isEqual:UIKeyInputEscape]) { [self done]; return; }
    NSDictionary *keys=@{UIKeyInputUpArrow:@(PadUp),UIKeyInputDownArrow:@(PadDown),
        UIKeyInputLeftArrow:@(PadLeft),UIKeyInputRightArrow:@(PadRight),@"\r":@(PadCross)};
    [self controller:[keys[cmd.input] unsignedShortValue]];
}
- (void)revert {
    if (SinnerStorageBusy()) return;
    [_values setDictionary:_initial];
    [_layouts revert:_values];
    _lastHeight=nil;
    [self render];
}
- (void)viewWillAppear:(BOOL)animated {
    [super viewWillAppear:animated];
    _legend.hidden=!showFocus();
    if (!_page || _page==2 || _page==5 || _page==6 || _page==7 || _controllerPage || _reloadOnReturn) [self render];
}
- (void)done {
    if (measuring || SinnerStorageBusy()) return;
    if (_page==5) {
        if ([self bindingProblem]) return;
        _values[_editingBinding[0]]=@(_draft);
        for (FaythOptions *p in self.navigationController.viewControllers.reverseObjectEnumerator) {
            if (p.page==7) { [self.navigationController popToViewController:p animated:YES]; return; }
        }
    }
    if (_page) [self.navigationController popViewControllerAnimated:YES];
    else [self finish:1];
}
- (void)finish:(int)action {
    if (!sheetReady || measuring || SinnerStorageBusy() || result || (_mode==2 && cardBusy && action!=1)) return;
#if SINNER_PORTABLE
    // Escape and the quick-load confirmation can also dismiss the sheet.
    if (_mode == 1 && !canStart()) return;
#endif
    sheetReady=NO;
    [_layouts apply:_values];
    NSMutableString *text=[NSMutableString string];
    for (NSString *key in _values) {
        if (SinnerControllerDefaults()[key] || [key isEqual:@"camera"] || [_initial[key] isEqual:_values[key]]) continue;
        if ([deviceKeys() containsObject:key])
            [NSUserDefaults.standardUserDefaults setObject:_values[key] forKey:key];
        else [text appendFormat:@"%@=%@\n",key,_values[key]];
    }
    // Exact 1× and 2× scales never use dynamic resolution.
    if (!SinnerIsRenderHeight(_values[@"resolution"]))
        [NSUserDefaults.standardUserDefaults setObject:@0 forKey:@"autoScale"];
    changes=[text copy];
    [self.navigationController dismissViewControllerAnimated:YES completion:^{
        resetKeyboard(); playing=YES; hidePauseIcon(); padPrefs(self.values); result=action;
    }];
}
- (FaythOptions *)child:(int)page {
    FaythOptions *p=[FaythOptions new];
    p.page=page; p.mode=_mode; p.values=_values; p.initial=_initial; p.layouts=_layouts; p.packs=_packs; p.voices=_voices;
    p.bindings=_bindings; p.sigils=_sigils;
    return p;
}
- (void)open:(int)page {
    [self.navigationController pushViewController:[self child:page] animated:YES];
}
- (void)showPanel:(NSString *)title content:(void (^)(FaythOptions *))content {
    FaythOptions *p=[self child:9];
    p.panelTitle=title; p.content=content;
    [self.navigationController pushViewController:p animated:YES];
}
- (void)controller:(SinnerPad)command {
    if (self.meter) {
        if (command & PadSelect) [self done];
        return;
    }
    if (command & PadCircle) {
        if (_page) [self.navigationController popViewControllerAnimated:YES];
        else if (_mode==2) [self finish:1];
    } else if (command & PadSelect) {
        if (_confirmation) [self.navigationController popViewControllerAnimated:YES];
        else if (_page==5) [self done];
        else [self finish:1];
    } else if (command & PadTriangle) {
        if (!_page) [self revert];
        else [self done];
    } else {
        [_focus handle:command];
    }
}
- (void)editBinding:(NSArray<NSString *> *)entry {
    FaythOptions *editor=[self child:5];
    editor.editingBinding=entry;
    editor.draft=_values[entry[0]].unsignedShortValue;
    [self.navigationController pushViewController:editor animated:YES];
}
- (NSString *)bindingProblem {
    if (!_draft && [_editingBinding[0] isEqual:@"mod_buttons"])
        return @"Choose at least one button for fast-forward.";
    for (NSArray<NSString *> *entry in _bindings) {
        if ([entry[0] isEqual:_editingBinding[0]]) continue;
        if (sinner_shortcut_conflict(_draft,_values[entry[0]].unsignedShortValue))
            return [NSString stringWithFormat:@"Conflicts with %@ (%@). Choose a different combination.",entry[1],buttonSummary(_values[entry[0]].unsignedShortValue,_values)];
    }
    return nil;
}
- (UIStackView *)card:(NSString *)heading {
    UIStackView *s=stack(@[],YES);
    s.backgroundColor=UIColor.tertiarySystemFillColor;
    s.layer.cornerCurve=kCACornerCurveContinuous; s.layer.cornerRadius=20;
    s.layoutMarginsRelativeArrangement=YES; s.directionalLayoutMargins=NSDirectionalEdgeInsetsMake(15,17,15,17);
    if (heading) {
        UILabel *l=label(heading,UIFontTextStyleHeadline,UIColor.labelColor);
        l.accessibilityTraits=UIAccessibilityTraitHeader; [s addArrangedSubview:l];
    }
    [_body addArrangedSubview:s]; return s;
}
- (void)note:(NSString *)text in:(UIStackView *)s {
    [s addArrangedSubview:label(text,UIFontTextStyleFootnote,UIColor.secondaryLabelColor)];
}
- (void)confirm:(NSString *)title message:(NSString *)message action:(NSString *)verb
        perform:(void (^)(void))perform {
    // A native navigation page keeps all prompts in the same controller
    // focus system. Cancel always takes initial focus.
    [self showPanel:title content:^(FaythOptions *page){
        page.confirmation=YES;
        __weak FaythOptions *prompt=page;
        UIStackView *card=[page card:nil];
        [card addArrangedSubview:label(message,UIFontTextStyleBody,UIColor.labelColor)];
        UIButton *cancel=button(@"Cancel",@"xmark",YES,^{ [prompt done]; });
        cancel.accessibilityIdentifier=@"cancel";
        [card addArrangedSubview:cancel];
        UIButton *confirm=button(verb,nil,NO,perform);
        confirm.accessibilityIdentifier=@"confirm";
        confirm.tintColor=UIColor.systemOrangeColor;
        [card addArrangedSubview:confirm];
    }];
}
- (void)notice:(NSString *)title message:(NSString *)message {
    [self showPanel:title content:^(FaythOptions *page){
        __weak FaythOptions *notice=page;
        UIStackView *card=[page card:nil];
        [card addArrangedSubview:label(message,UIFontTextStyleBody,UIColor.labelColor)];
        [card addArrangedSubview:button(@"OK",@"checkmark",YES,^{ [notice done]; })];
    }];
}
- (void)finishSave:(int)action item:(NSDictionary *)item {
    permitReplacement(action==5?item:nil);
    if (action==8) selectedImport=[item[@"path"] lastPathComponent];
    else selectedSlot=[item[@"slot"] unsignedIntValue];
    [self finish:action];
}
- (UILabel *)row:(NSString *)title control:(UIView *)v in:(UIStackView *)s {
    UILabel *t=label(title,UIFontTextStyleBody,UIColor.labelColor);
    [t setContentHuggingPriority:240 forAxis:UILayoutConstraintAxisHorizontal];
    [v setContentCompressionResistancePriority:760 forAxis:UILayoutConstraintAxisHorizontal];
    UIStackView *row=stack(@[t,v],UIContentSizeCategoryIsAccessibilityCategory(self.traitCollection.preferredContentSizeCategory));
    [row.heightAnchor constraintGreaterThanOrEqualToConstant:38].active=YES;
    [s addArrangedSubview:row];
    return t;
}
- (void)change:(NSString *)key to:(NSNumber *)v {
    if ([key hasPrefix:@"padTo"]) {
        if (SinnerAssign(_values,key,v)) [self render];
        return;
    }
    _values[key]=v;
    if ([key isEqual:@"camera"]) {
        _values[@"widescreen"]=@(v.intValue!=0);
        if (v.intValue) _values[@"wide_ten"]=@(v.intValue==1);
    }
    if ([key isEqual:@"resolution"]) {
        if (SinnerIsRenderHeight(v)) _lastHeight=v;
        else { _values[@"fsr"]=@0; _values[@"autoScale"]=@0; }
    }
    [self render];
}
- (UISwitch *)toggle:(NSString *)key title:(NSString *)title in:(UIStackView *)s {
    UISwitch *v=[UISwitch new]; v.on=_values[key].boolValue; v.onTintColor=[UIColor colorWithRed:0 green:.65 blue:.56 alpha:1];
    v.accessibilityIdentifier=key; v.accessibilityLabel=title;
    __weak typeof(self) weak=self;
    [v addAction:[UIAction actionWithHandler:^(UIAction *a){ [weak change:key to:@([(UISwitch *)a.sender isOn])]; }] forControlEvents:UIControlEventValueChanged];
    [self row:title control:v in:s]; return v;
}
- (void)segments:(NSString *)key title:(NSString *)title values:(NSArray *)numbers labels:(NSArray *)titles in:(UIStackView *)s {
    UISegmentedControl *v=[[UISegmentedControl alloc] initWithItems:titles];
    NSUInteger i=[numbers indexOfObject:_values[key]]; if(i!=NSNotFound) v.selectedSegmentIndex=i;
    v.accessibilityIdentifier=key; v.accessibilityLabel=title;
    [v.heightAnchor constraintGreaterThanOrEqualToConstant:42].active=YES;
    __weak typeof(self) weak=self;
    [v addAction:[UIAction actionWithHandler:^(UIAction *a){
        NSInteger n=[(UISegmentedControl*)a.sender selectedSegmentIndex];
        if(n>=0) [weak change:key to:numbers[n]];
    }] forControlEvents:UIControlEventValueChanged];
    [s addArrangedSubview:v];
}
- (UIButton *)menu:(NSString *)key title:(NSString *)title values:(NSArray *)numbers labels:(NSArray *)titles in:(UIStackView *)s {
    NSMutableArray *items=[NSMutableArray array];
    BOOL gamepadSetting=SinnerControllerDefaults()[key]!=nil;
    SinnerPromptFamily editingFamily=_layouts.family;
    UIButtonConfiguration *c=style(NO); c.image=[UIImage systemImageNamed:@"chevron.up.chevron.down"];
    c.imagePlacement=NSDirectionalRectEdgeTrailing; c.buttonSize=UIButtonConfigurationSizeSmall;
    __weak typeof(self) weak=self;
    for (NSUInteger i=0;i<numbers.count;i++) {
        NSNumber *n=numbers[i]; NSString *name=titles?titles[i]:percent(n);
        UIAction *a=[UIAction actionWithTitle:name image:nil identifier:nil handler:^(UIAction *a){
            if (!gamepadSetting || editingFamily==weak.layouts.family) [weak change:key to:n];
        }];
        if ([_values[key] isEqual:n]) { a.state=UIMenuElementStateOn; c.title=name; }
        [items addObject:a];
    }
    if(!c.title) c.title=@"Unavailable";
    UIButton *b=[UIButton buttonWithConfiguration:c primaryAction:nil];
    b.accessibilityIdentifier=key; b.accessibilityLabel=title; b.accessibilityValue=c.title;
    b.menu=[UIMenu menuWithChildren:items]; b.showsMenuAsPrimaryAction=YES;
    // Keep touch popovers. A controller gets a scrollable list with the
    // current choice focused, or can step values directly with left/right.
    [_focus bind:b action:^(NSInteger direction){
        NSInteger selected=[numbers indexOfObject:weak.values[key]];
        if (selected==NSNotFound) selected=0;
        if (direction) {
            NSInteger next=MAX(0,MIN((NSInteger)numbers.count-1,selected+direction));
            [weak change:key to:numbers[next]];
            return;
        }
        [weak showPanel:title content:^(FaythOptions *page){
            __weak FaythOptions *picker=page;
            page.controllerPage=gamepadSetting;
            if (gamepadSetting && editingFamily!=page.layouts.family) {
                [page note:@"Controller changed. Open the setting again for the active controller." in:page.body];
                [page.body addArrangedSubview:button(@"Back",@"chevron.left",YES,^{ [picker done]; })];
                return;
            }
            for (NSInteger i=0;i<(NSInteger)numbers.count;i++) {
                NSString *name=titles?titles[i]:percent(numbers[i]);
                UIButton *option=button(name,i==selected?@"checkmark":nil,i==selected,^{
                    if (!gamepadSetting || editingFamily==weak.layouts.family) [weak change:key to:numbers[i]];
                    [picker done];
                });
                option.accessibilityIdentifier=[NSString stringWithFormat:@"%@-%ld",key,(long)i];
                if (i==selected) page.focus.identifier=option.accessibilityIdentifier;
                [page.body addArrangedSubview:option];
            }
        }];
    }];
    [self row:title control:b in:s]; return b;
}
- (void)slider:(NSString *)key title:(NSString *)title in:(UIStackView *)s {
    UISlider *v=[UISlider new]; v.maximumValue=100; v.minimumValue=[key isEqual:@"padOpacity"]?15:0;
    v.value=_values[key].floatValue; v.accessibilityLabel=title; v.accessibilityIdentifier=key;
    UILabel *pct=label(percent(_values[key]),UIFontTextStyleSubheadline,aqua());
    pct.textAlignment=NSTextAlignmentRight; [pct.widthAnchor constraintGreaterThanOrEqualToConstant:52].active=YES;
    __weak typeof(self) weak=self;
    [v addAction:[UIAction actionWithHandler:^(UIAction *a){
        NSNumber *n=@(lroundf([(UISlider*)a.sender value])); weak.values[key]=n; pct.text=percent(n);
    }] forControlEvents:UIControlEventValueChanged];
    UILabel *l=label(title,UIFontTextStyleBody,UIColor.labelColor);
    [l.widthAnchor constraintGreaterThanOrEqualToConstant:105].active=YES;
    [s addArrangedSubview:stack(@[l,v,pct],NO)];
}
- (void)render {
    if (!_page) {
        BOOL edits=[_layouts hasChanges:_values];
        for (NSString *key in _values)
            if (!SinnerControllerDefaults()[key] && ![_initial[key] isEqual:_values[key]]) edits=YES;
        self.navigationItem.rightBarButtonItem.enabled=edits;
    }
    [_focus beginRebuild];
    for (UIView *v in _body.arrangedSubviews.copy) [v removeFromSuperview];
    __weak typeof(self) weak=self;
    UIStackView *s;
    switch (_page) {
    case 0: {
#if SINNER_PORTABLE
        if (_mode==1) {
            UILabel *status=label(buildStatus(),UIFontTextStyleFootnote,aqua());
            status.accessibilityIdentifier=@"buildStatus";
            status.textAlignment=NSTextAlignmentCenter;
            [_body addArrangedSubview:status];
            launchStatus=status;
            if (launchState==Preparing) {
                UIProgressView *bar=[UIProgressView new];
                bar.progressTintColor=aqua();
                bar.accessibilityLabel=@"Metal setup steps completed";
                [_body addArrangedSubview:bar];
                launchProgress=bar;
            }
        }
#endif
        UILabel *duration=label(playClock.summary,UIFontTextStyleFootnote,UIColor.secondaryLabelColor);
        duration.accessibilityIdentifier=@"playtime";
        duration.textAlignment=NSTextAlignmentCenter;
        duration.font=[UIFont monospacedDigitSystemFontOfSize:duration.font.pointSize weight:UIFontWeightRegular];
        duration.adjustsFontForContentSizeCategory=YES;
        [_body addArrangedSubview:duration];
        UIButton *go=button(_mode==1?@"Play":@"Resume",@"play.fill",YES,^{[weak finish:1];});
        go.accessibilityIdentifier=@"resume";
        [_body addArrangedSubview:go];
        UIButton *load=button(@"Quick Load",@"clock.arrow.circlepath",NO,^{[weak open:6];});
        load.accessibilityIdentifier=@"quickLoad";
        if (_mode==1) {
#if SINNER_PORTABLE
            UIButton *latest=[self latestButton];
            if (latest) [_body addArrangedSubview:latest];
            playButton=go; quickButton=load; continueButton=latest;
            updateLaunchActions();
#endif
            [_body addArrangedSubview:load];
        }
        else {
            UIButton *save=button(@"Quick Save",@"square.and.arrow.down",NO,^{[weak finish:3];});
            save.accessibilityIdentifier=@"quickSave";
            save.enabled=load.enabled=!cardBusy;
            UIStackView *pair=stack(@[save,load],NO);
            pair.distribution=UIStackViewDistributionFillEqually;
            [_body addArrangedSubview:group(pair)];
        }
        UIButton *recent=[self recentSavesButton];
        if (recent) {
            recent.enabled=!cardBusy;
#if SINNER_PORTABLE
            if (_mode==1) { recentButton=recent; updateLaunchActions(); }
#endif
            [_body addArrangedSubview:recent];
        }
        NSString *folder=SinnerSaveFolders.current.active;
        if (folder.length) [self note:[@"Save folder · " stringByAppendingString:folder] in:_body];
        UIButton *backup=button(@"Memory Card & Backups",@"externaldrive",NO,^{ [weak openCard]; });
        backup.accessibilityIdentifier=@"backupCard";
        backup.enabled=!cardBusy;
        [_body addArrangedSubview:backup];
        if (_backupWarning) [self note:_backupWarning in:_body];
        if (cardBusy) [self note:@"Your memory card is busy. Resume and wait for the save to finish." in:_body];
        NSArray *names=@[@"Graphics",@"Controls & Display",@"Audio & Language",@"Gameplay"];
        NSArray *symbols=@[@"cube",@"gamecontroller",@"speaker.wave.2",@"wand.and.stars"];
        for (int i=0;i<4;i+=2) {
            UIStackView *row=stack(@[button(names[i],symbols[i],NO,^{[weak open:i+1];}),button(names[i+1],symbols[i+1],NO,^{[weak open:i+2];})],NO);
            if (self.view.bounds.size.width<460 || UIContentSizeCategoryIsAccessibilityCategory(self.traitCollection.preferredContentSizeCategory)) { row.axis=UILayoutConstraintAxisVertical; row.alignment=UIStackViewAlignmentFill; }
            row.distribution=UIStackViewDistributionFillEqually; [_body addArrangedSubview:group(row)];
        }

        [_body addArrangedSubview:[self presetsButton]];
        [_body addArrangedSubview:SinnerAction(@"Transfer Settings",@"slider.horizontal.3",@"transferSettings",NO,^{
            [weak openSettingsTransfer];
        })];
        s=[self card:@"Internal resolution"];
        NSInteger h=_values[@"resolution"].integerValue;
        BOOL preset=SinnerIsRenderHeight(@(h));
        NSNumber *height=preset?@(h):(_lastHeight?:_initial[@"resolution"]);
        if (!SinnerIsRenderHeight(height)) height=@1080;
        [self segments:@"resolution" title:@"Render size" values:@[@416,@832,height]
                labels:@[@"1× Original",@"2×",@"Height preset"] in:s];
        BOOL adaptive=preset && _values[@"autoScale"].boolValue;
        if(preset) {
            CGSize size=surface.window.windowScene.screen.nativeBounds.size;
            NSInteger native=SinnerDisplayHeight((NSInteger)size.width,(NSInteger)size.height,_values);
            NSArray *heights=SinnerRenderHeights(native,height);
            NSMutableArray *labels=[NSMutableArray array];
            for (NSNumber *rows in heights) [labels addObject:SinnerRenderLabel(rows,native)];
            UIButton *pixels=[self menu:@"resolution" title:@"Render height" values:heights labels:labels in:s];
            if (native && h>=native && !_values[@"retinaOutput"].boolValue)
                [self note:@"Turn on Retina output to present at full display resolution." in:s];
            pixels.accessibilityIdentifier=@"resolutionHeight";
        }
        BOOL wide=_values[@"widescreen"].boolValue;
        BOOL fit=wide && !_values[@"expand_y"].boolValue, ten=_values[@"wide_ten"].boolValue;
        BOOL fsr=preset && _values[@"fsr"].boolValue;
        NSInteger source=fsr?of_fsr_source((uint16_t)h):h;
        NSString *details=[NSString stringWithFormat:@"%@ %@",
            adaptive?@"Maximum render size":@"Render size",sizeLabel(source,fit,ten)];
        if(fsr) details=[details stringByAppendingFormat:@"   →   FSR 1  %@",sizeLabel(h,fit,ten)];
        UILabel *pixels=label(details,UIFontTextStyleFootnote,aqua());
        pixels.accessibilityIdentifier=@"renderDimensions";
        [s addArrangedSubview:pixels];
        if(preset) {
            [self toggle:@"autoScale" title:@"Auto resolution" in:s];
            if(adaptive) [self note:@"Heat or sustained slowdown lowers detail. A minute of stable play lets it rise again." in:s];
        } else {
            [self note:@"Fixed internal size. Select Height preset for Auto resolution or FSR 1." in:s];
        }
        if (of_resolution_fallback() && [_initial[@"resolution"] isEqual:@(h)]) {
            [self note:@"The renderer could not allocate the requested textures. It is using 1× without changing your saved choice. Select another size or relaunch to try again." in:s];
        }
        if(h>=1440) [self note:@"High resolutions increase memory use and can slow demanding scenes." in:s];
        [s addArrangedSubview:label(@"Camera view",UIFontTextStyleHeadline,UIColor.labelColor)];
        [self segments:@"camera" title:@"Camera view" values:@[@0,@1,@2] labels:@[@"Original  4:3",@"16:10",@"16:9"] in:s];
        if(wide) {
            [self toggle:@"expand_y" title:@"Expand vertically (Beta)" in:s];
            [self note:fit?@"Keep the wider field of view and show more above and below on a 4:3 iPad.":@"Expanded 3D view with the original HUD. Some scripted shots may show gaps." in:s];
        }

        if(preset) {
            [self menu:@"fsr" title:@"Upscaler" values:@[@0,@1] labels:@[@"Off",@"FSR 1"] in:s];
            if(fsr) [self note:@"FSR 1 renders the 3D scene one step lower and enlarges it to the selected resolution." in:s];
        }
        [self menu:@"frame_rate" title:@"Frame rate" values:@[@0,@30,@60,@90,@120,@144,@165,@1000] labels:@[@"Original",@"30 fps",@"60 fps",@"90 fps",@"120 fps",@"144 fps",@"165 fps",@"Unlimited"] in:s];
        [self note:[NSString stringWithFormat:@"The cap limits interpolated frames without changing game speed. This display supports up to %ld Hz.",(long)surface.window.windowScene.screen.maximumFramesPerSecond] in:s];
        [self menu:@"displaySync" title:@"VSync" values:@[@0,@1,@2] labels:@[@"Automatic",@"On",@"Off if supported"] in:s];
        NSArray *modes=@[@"", @"Synced (FIFO)", @"Mailbox", @"Immediate"];
        uint8_t current=atomic_load(&activeSync);
        NSString *status=_mode==2 && current && current<modes.count?[NSString stringWithFormat:@"Active output · %@",modes[current]]:@"";
        [self note:@"Automatic syncs 30 and 60 fps. Off requests a lower-latency mode. iPadOS may still sync to the display." in:s];
        if (status.length) [self note:status in:s];
        if (_mode==2 && of_sync_policy()==2 && current==1)
            [self note:@"This display kept VSync on. Your frame cap still applies." in:s];
        if(!fsr) {
            BOOL metal=of_spatial_available();
            [self menu:@"displayFilter" title:@"Display filter"
               values:metal?@[@0,@1,@2,@3,@4,@5]:@[@0,@1,@2,@3,@4]
               labels:metal?@[@"Bilinear",@"Crisp",@"Nearest",@"Bicubic",@"Bicubic + Sharpen",@"MetalFX Spatial"]: @[@"Bilinear",@"Crisp",@"Nearest",@"Bicubic",@"Bicubic + Sharpen"] in:s];
            if(_values[@"displayFilter"].intValue==5)
                [self note:@"Experimental. MetalFX enlarges smaller images to fit the display. Larger images use bilinear scaling." in:s];
        }
        if(!fsr && !_values[@"displayFilter"].intValue)
            [self toggle:@"antialias" title:@"Smooth edges" in:s];
        [self menu:@"font" title:@"Text style" values:fontOptions(@[@0,@6,@3,@1,@2,@4,@5,@7,@8],@9)
              labels:fontOptions(@[@"Original",@"HD",@"HD Slim",@"M PLUS Rounded",@"Chakra Petch",@"Share Tech",@"Rajdhani",@"Ubuntu",@"Electrolize"],@"My Font") in:s];
        if (_values[@"font"].intValue>0) {
            BOOL spatial=!fsr && _values[@"displayFilter"].intValue==5;
            [self toggle:@"nativeText" title:@"Native text (Beta)" in:s].enabled=spatial;
            [self note:spatial?@"Draw supported text and HUD layers after MetalFX. Enable Retina output for full display resolution.":@"Choose MetalFX Spatial to enable native text." in:s];
        }
        UILabel *tip=label(pauseHint(),UIFontTextStyleFootnote,UIColor.secondaryLabelColor);
        self.controllerHint=tip;
        [_body addArrangedSubview:tip];
        if (_mode==1 && [NSUserDefaults.standardUserDefaults boolForKey:@"checkSinnerReleases"]) {
            UILabel *status=label(releaseStatus,UIFontTextStyleFootnote,aqua());
            releaseLabel=status;
            [_body addArrangedSubview:status];
        }
        if (_mode==2) {
            UIButton *restart=button(@"Restart Game",@"arrow.clockwise",NO,^{
                [weak confirm:@"Restart Game?" message:@"Return to the opening logos. Unsaved progress will be lost. Your quick saves and memory card will stay unchanged."
                       action:@"Restart Game" perform:^{ [weak finish:9]; }];
            });
            restart.accessibilityIdentifier=@"restartGame";
            restart.enabled=!cardBusy;
            [_body addArrangedSubview:restart];
        }
        UIButton *quit=button(@"Quit Game",@"power",NO,^{
            [weak confirm:@"Quit Game?" message:@"Sinner will close. Any unsaved progress will be lost." action:@"Quit Game" perform:^{ [weak finish:6]; }];
        });
        quit.accessibilityIdentifier=@"quitGame";
        quit.enabled=!cardBusy;
        [_body addArrangedSubview:quit];
        break;
    }
    case 1: {
        _reloadOnReturn=YES;
        [_body addArrangedSubview:[self presetsButton]];
        s=[self card:@"Textures"];
        [self menu:@"anisotropy" title:@"Anisotropic filter" values:@[@1,@2,@4,@8,@16] labels:@[@"Original",@"2×",@"4×",@"8×",@"16×"] in:s];
        [self toggle:@"hd_textures" title:@"Use texture packs" in:s];
        [self note:@"Place compatible texture packs in the textures folder in " PLAYER_NAME @"’s Documents." in:s];
        [self toggle:@"mod_detailed" title:@"Detailed character models" in:s];
        [self note:@"Use the disc’s cutscene models in exploration and battles." in:s];
        s=[self card:@"Lighting"];
        [self toggle:@"shadows" title:@"Realistic shadows" in:s];
        if(_values[@"shadows"].boolValue){
            [self toggle:@"shadows_on_characters" title:@"Receive on characters" in:s];
            [self toggle:@"shadows_by_characters" title:@"Cast by characters" in:s];
            [self toggle:@"shadows_by_scenery" title:@"Cast by scenery" in:s];
            [self menu:@"shadow_strength" title:@"Strength" values:@[@0,@1,@2] labels:@[@"Light",@"Normal",@"Strong"] in:s];
        }
        s=[self card:@"Graphics test"];
        [self note:@"Test the paused scene offscreen with the settings in use. Pending edits apply on resume. The latest timings are saved locally in Files → Sinner → speed_test.txt." in:s];
        UIButton *runTest=button(@"Run Graphics Test",@"speedometer",NO,^{
            if (!canMeasure || measuring || result) return;
            measuring=YES;
            measureButton.enabled=NO;
            measureLabel.text=@"Measuring the current scene…";
            weak.navigationItem.hidesBackButton=YES;
            weak.navigationItem.rightBarButtonItem.enabled=NO;
            result=7;
        });
        measureButton=runTest;
        runTest.accessibilityIdentifier=@"graphicsTest";
        runTest.enabled=canMeasure;
        [s addArrangedSubview:runTest];
        UILabel *testSummary=label(canMeasure?(measurement?:@"Ready"):@"Pause during play to run this test.",UIFontTextStyleSubheadline,aqua());
        measureLabel=testSummary;
        testSummary.accessibilityIdentifier=@"graphicsResult";
        [s addArrangedSubview:testSummary];
        break;
    }
    case 2: {
        UIButton *controller=button(@"Controller Settings",@"gamecontroller.fill",NO,^{ [weak openController]; });
        controller.accessibilityIdentifier=@"controllerSettings";
        [_body addArrangedSubview:controller];
        UIButton *shortcuts=button(@"Button Shortcuts",@"gamecontroller",NO,^{[weak open:7];});
        shortcuts.accessibilityIdentifier=@"shortcuts";
        [_body addArrangedSubview:shortcuts];
        s=[self card:@"Touch controls"];
        [self toggle:@"hideButtons" title:@"Hide touch buttons" in:s];
        if(!_values[@"hideButtons"].boolValue) [self slider:@"padOpacity" title:@"Opacity" in:s];
        if(!_values[@"hideButtons"].boolValue) {
            [self toggle:@"showSticks" title:@"Analog sticks" in:s];
            [self toggle:@"hideGamepad" title:@"Hide with a gamepad" in:s];
            [self toggle:@"hideKeyboard" title:@"Hide with a keyboard" in:s];
            if(CHHapticEngine.capabilitiesForHardware.supportsHaptics)
                [self toggle:@"hapticTouch" title:@"Button haptics" in:s];
            [self note:@"Drag L or R to move. × lights up when you can interact or confirm. You can always tap it. L3 and R3 are at the top beside L1 and R1. You can also double-tap and hold a stick." in:s];
        }
        [self note:@"Tap near the top center to show Pause for three seconds, then tap the icon. This works even when the touch buttons are hidden." in:s];
        s=[self card:@"Controller"];
        [self note:SinnerMenuHelp(controllerLayout) in:s];
        s=[self card:@"Keyboard shortcuts"];
        [self note:@"In Glass, use arrows to move and adjust, Return to choose, and Escape to go back.\n\nWASD   Left stick      Arrows   D-pad\nZ X C V   □ × ○ △      Q E   L1 R1      1 3   L2 R2\nReturn   Start      Space   Select      Esc   Pause / Resume      F2   Pause" in:s];
        s=[self card:@"Display"];
        [self toggle:@"retinaOutput" title:@"Retina output" in:s];
        [self note:@"Present at full display resolution. This increases GPU load independently of the game resolution." in:s];
        [self menu:@"fps_counter" title:@"Performance" values:@[@0,@1,@2,@3,@4] labels:@[@"Off",@"Top right",@"Top left",@"Bottom right",@"Bottom left"] in:s];
        [self toggle:@"menu_hint" title:@"Show menu hint at startup" in:s];
        s=[self card:@"Text style"];
        [self note:@"HD uses Cabin. HD Slim uses Barlow Condensed. Choose another typeface here or change which elements use it." in:s];
        [self menu:@"font" title:@"Typeface" values:fontOptions(@[@0,@1,@2,@3,@4,@5,@6,@7,@8],@9) labels:fontOptions(@[@"Original",@"M PLUS Rounded",@"Chakra Petch",@"Barlow Condensed",@"Share Tech",@"Rajdhani",@"Cabin",@"Ubuntu",@"Electrolize"],@"My Font") in:s];
        [self note:@"For My Font, put font.ttf or font.otf in the Sinner folder in Files and reopen the app. An optional font-numbers.ttf or .otf changes the digits." in:s];
        if(_values[@"font"].intValue){
            [self toggle:@"font_subtitles" title:@"Subtitles" in:s];
            [self toggle:@"font_menus" title:@"Menus" in:s];
            [self toggle:@"font_icons" title:@"Icons and damage" in:s];
        }
        s=[self card:@"Sinner updates"];
        [self toggle:@"checkSinnerReleases" title:@"Check on launch" in:s];
        NSDictionary *app=NSBundle.mainBundle.infoDictionary;
        [self note:[NSString stringWithFormat:@"Installed · %@ (build %@). Checks GitHub for a public release, including previews. Installation stays manual.",app[@"CFBundleShortVersionString"],app[@"CFBundleVersion"]] in:s];
        UIButton *check=button(@"Check Now",@"arrow.clockwise",NO,^{ checkRelease(); });
        check.enabled=!checkingRelease;
        releaseCheck=check;
        [s addArrangedSubview:check];
        UILabel *status=label(releaseStatus,UIFontTextStyleFootnote,aqua());
        releaseLabel=status; [s addArrangedSubview:status];
        break;
    }
    case 3: {
        s=[self card:@"Volume"];
        [self slider:@"volume" title:@"Master" in:s];
        [self slider:@"music" title:@"Music" in:s];
        [self slider:@"effects" title:@"Effects" in:s];
        [self slider:@"voices" title:@"Voices" in:s];
        s=[self card:@"Playback"];
        [self toggle:@"extraAudioBuffer" title:@"Extra audio buffering" in:s];
        [self note:@"Turn this on if sound cuts out. Sinner keeps more audio ready, which can delay speech slightly." in:s];
        s=[self card:@"Language"];
        NSArray *names=@[@"Disc language",@"Français",@"English",@"Deutsch",@"Italiano",@"Español"];
        NSUInteger disc=(_packs>>8)&7;
        NSString *base=(disc>0 && disc<names.count)?[names[disc] stringByAppendingString:@" (disc)"]:names[0];
        NSMutableArray *ids=[NSMutableArray arrayWithObject:@0], *titles=[NSMutableArray arrayWithObject:base];
        for(int i=1;i<=5;i++) if(_packs & (1u<<i)){ [ids addObject:@(i)]; [titles addObject:names[i]]; }
        if(disc!=2 && !(_packs & (1u<<2))) {
            [ids addObject:@2]; [titles addObject:@"Prefer English"];
        }
        if(disc!=2 && !(_packs & (1u<<2))) [self note:@"Prefer English uses disc text until you add language-english.bin from an English PAL disc in Files and restart." in:s];
        [self menu:@"language" title:@"Game text" values:ids labels:titles in:s].enabled=ids.count>1;
        [self toggle:@"japanese_voices" title:@"Japanese voices" in:s].enabled=_voices;
        [self note:@"Additional text and voice choices require installed language or voice data." in:s];
        break;
    }
    case 4: {
        s=[self card:@"Travel"];
        [self menu:@"mod_encounters" title:@"Random encounters" values:@[@0,@50,@100,@200] labels:nil in:s];
        [self toggle:@"mod_skip" title:@"Hold × to skip cutscenes" in:s];
        [self menu:@"mod_speed" title:@"Fast-forward" values:@[@100,@150,@200,@300,@400,@600,@800] labels:@[@"Off",@"1.5×",@"2×",@"3×",@"4×",@"6×",@"8×"] in:s];
        [self toggle:@"mod_speed_music" title:@"Keep music at normal speed" in:s];
        [self toggle:@"mod_speed_cut" title:@"Mute voices and effects" in:s];
        [self note:@"These two audio options apply only during fast-forward." in:s];
        [_body addArrangedSubview:button(@"Speed buttons",@"gamecontroller",NO,^{[weak editBinding:weak.bindings.firstObject];})];
        s=[self card:@"Battle"];
        [self toggle:@"mod_sensor" title:@"Sensor" in:s];
        [self toggle:@"mod_ap_all" title:@"AP for everyone" in:s];
        [self menu:@"mod_enemies" title:@"Enemy strength" values:@[@50,@100,@150,@200,@300] labels:nil in:s];
        NSArray *rates=@[@100,@150,@200,@300,@500,@1000];
        [self menu:@"mod_damage" title:@"Damage dealt" values:rates labels:nil in:s];
        [self menu:@"mod_defense" title:@"Party defense" values:rates labels:nil in:s];
        [self menu:@"mod_ap" title:@"AP earned" values:rates labels:nil in:s];
        [self note:@"100% uses the original game balance." in:s];
        s=[self card:@"Optional cheats"];
        [self toggle:@"cheat_al_bhed" title:@"Translate Al Bhed" in:s];
        [self note:@"Read all Al Bhed dialogue. You can still find and collect the primers." in:s];
        UIButton *sigils=button(@"Celestial Weapon Sigils",@"seal",NO,^{[weak open:8];});
        sigils.accessibilityIdentifier=@"sigils";
        sigils.enabled=_mode==2 && _sigils>=0;
        [s addArrangedSubview:sigils];
        [self note:sigils.enabled?@"Give one sigil at a time. Saving keeps it in your inventory.":@"Pause during play when the memory card is idle to give a sigil." in:s];
        break;
    }
    case 6:
        [self renderSaves];
        break;
    case 5: {
        // Back abandons this draft. Done commits a valid combination to the
        // parent sheet only. Revert still restores all original bindings.
        NSString *key=_editingBinding[0];
        NSString *problem=[self bindingProblem];
        self.navigationItem.rightBarButtonItem.enabled=problem==nil;
        s=[self card:_draft?buttonSummary(_draft,_values):@"Unassigned"];
        if (problem) {
            UILabel *warning=label(problem,UIFontTextStyleSubheadline,UIColor.systemOrangeColor);
            warning.accessibilityIdentifier=@"shortcutConflict";
            [s addArrangedSubview:warning];
        } else if (!_draft) {
            [self note:_values[key].intValue?@"Tap Done to remove this shortcut.":@"Choose one or more buttons, then tap Done." in:s];
        } else if (!(_draft & (_draft-1))) {
            [self note:@"A single button also performs its normal in-game action." in:s];
        } else {
            [self note:@"Press the selected buttons together." in:s];
        }
        if ([key isEqual:@"shortcut_quick_load"]) [self note:@"Hold for one second to load the latest quick save. Unsaved progress will be lost." in:s];
        if ([key isEqual:@"mod_buttons"]) [self note:@"Set the fast-forward speed in Gameplay." in:s];
        SinnerController layout=SinnerPromptLayout(SinnerLayout(_values));
        NSArray *physical=SinnerPhysicalNames(layout.prompts);
        [SinnerButtonNames() enumerateObjectsUsingBlock:^(NSString *name, NSUInteger i, BOOL *stop){
            uint16_t bit=SinnerButtonBit(i);
            UISwitch *v=[UISwitch new];
            NSString *input=physical[SinnerSourceButton(layout,i)];
            NSString *text=[input isEqual:name]?name:[NSString stringWithFormat:@"%@  →  %@",input,name];
            v.on=(self.draft & bit)!=0; v.accessibilityLabel=text;
            v.accessibilityIdentifier=[@"shortcutButton-" stringByAppendingString:name];
            [v addAction:[UIAction actionWithHandler:^(UIAction *a){
                weak.draft ^= bit;
                [weak render];
            }] forControlEvents:UIControlEventValueChanged];
            SinnerSetButtonLabel([self row:text control:v in:s],layout,i);
        }];
        if (![key isEqual:@"mod_buttons"] && _draft) {
            UIButton *clear=button(@"Clear Shortcut",@"xmark.circle",NO,^{weak.draft=0; [weak render];});
            clear.accessibilityIdentifier=@"clearShortcut";
            [s addArrangedSubview:clear];
        }
        break;
    }
    case 7: {
        s=[self card:@"Assigned buttons"];
        [self note:@"Use a controller, touch buttons or their keyboard equivalents. Tap a shortcut to change it. Fast-forward keeps its buttons even when turned off." in:s];
        NSMutableArray<NSString *> *categories=[NSMutableArray array];
        NSMutableDictionary<NSString *,NSMutableArray *> *groups=[NSMutableDictionary dictionary];
        for (NSArray<NSString *> *entry in _bindings) {
            NSString *key=entry[0], *name=entry[1], *group=entry[2];
            uint16_t mask=_values[key].unsignedShortValue;
            if (mask) {
                UIButton *edit=button(name,@"gamecontroller",NO,^{[weak editBinding:entry];});
                UIButtonConfiguration *c=edit.configuration;
                c.subtitle=buttonSummary(mask,_values);
                c.titleAlignment=UIButtonConfigurationTitleAlignmentLeading;
                edit.configuration=c; edit.contentHorizontalAlignment=UIControlContentHorizontalAlignmentLeading;
                edit.accessibilityIdentifier=key; edit.accessibilityLabel=name; edit.accessibilityValue=c.subtitle;
                [s addArrangedSubview:edit];
            } else {
                if (!groups[group]) { [categories addObject:group]; groups[group]=[NSMutableArray array]; }
                [groups[group] addObject:[UIAction actionWithTitle:name image:nil identifier:nil handler:^(UIAction *a){
                    [weak editBinding:entry];
                }]];
            }
        }
        NSMutableArray *menus=[NSMutableArray array];
        for (NSString *group in categories) {
            [menus addObject:[UIMenu menuWithTitle:group children:groups[group]]];
        }
        if (menus.count) {
            UIButtonConfiguration *c=style(YES); c.title=@"Add Shortcut"; c.image=[UIImage systemImageNamed:@"plus"];
            UIButton *add=[UIButton buttonWithConfiguration:c primaryAction:nil];
            add.accessibilityIdentifier=@"addShortcut";
            add.menu=[UIMenu menuWithChildren:menus]; add.showsMenuAsPrimaryAction=YES;
            [_focus bind:add action:^(NSInteger direction){
                if (direction) return;
                [weak showPanel:@"Add Shortcut" content:^(FaythOptions *page){
                    __weak FaythOptions *list=page;
                    for (NSString *category in categories) {
                        UIStackView *section=[page card:category];
                        for (NSArray *entry in weak.bindings) {
                            if (![entry[2] isEqual:category] || weak.values[entry[0]].intValue) continue;
                            UIButton *item=button(entry[1],@"plus",NO,^{ [list editBinding:entry]; });
                            item.accessibilityIdentifier=entry[0];
                            [section addArrangedSubview:item];
                        }
                    }
                }];
            }];
            [add.heightAnchor constraintGreaterThanOrEqualToConstant:46].active=YES;
            [_body insertArrangedSubview:add atIndex:0];
        }
        [self note:@"Quick Save creates a new slot. Hold Quick Load for one second to return to the latest quick save." in:_body];
        break;
    }
    case 8: {
        s=[self card:@"Key items"];
        [self note:@"Each sigil belongs to a Celestial Weapon. Make a separate save before giving one if you want to earn it later." in:s];
        // Same order as SIGILS in ffx-rewritten. Never persist a grant as a setting.
        NSArray *names=@[@"Sun",@"Moon",@"Saturn",@"Jupiter",@"Mercury",@"Mars",@"Venus"];
        NSArray *characters=@[@"Tidus",@"Yuna",@"Kimahri",@"Wakka",@"Rikku",@"Auron",@"Lulu"];
        for (int i=0;i<7;i++) {
            NSString *title=[NSString stringWithFormat:@"%@ Sigil · %@", names[i],characters[i]];
            BOOL owned=(_sigils & (1 << i))!=0;
            UIButton *give=button(owned?@"Owned":@"Give",owned?@"checkmark":@"plus",NO,^{
                NSString *prompt=[NSString stringWithFormat:@"Give %@ the %@ Sigil?",characters[i],names[i]];
                [weak confirm:prompt message:@"This adds the sigil to your inventory and applies your settings. Your next save will keep the sigil."
                    action:@"Give & Resume" perform:^{ [weak finish:10+i]; }];
            });
            give.enabled=!owned && _mode==2 && _sigils>=0 && !cardBusy;
            give.accessibilityIdentifier=[@"sigil-" stringByAppendingString:names[i]];
            give.accessibilityLabel=[NSString stringWithFormat:@"%@, %@",title,owned?@"Owned":@"Give"];
            [self row:title control:give in:s];
        }
        break;
    }
    case 9:
        if (_content) _content(self);
        break;
    }
    [self.view setNeedsLayout];
}
@end

void of_attach(UIView *view,UIView *pad) {
    observePlaytime();
    surface=view; padView=pad;
    [NSUserDefaults.standardUserDefaults registerDefaults:@{@"showSticks":@YES,@"hideGamepad":@YES,@"padOpacity":@100}];
    for(NSNotificationName event in @[GCKeyboardDidConnectNotification,GCKeyboardDidDisconnectNotification])
        [NSNotificationCenter.defaultCenter addObserverForName:event object:nil queue:NSOperationQueue.mainQueue
            usingBlock:^(NSNotification *note){
                if ([note.name isEqualToString:GCKeyboardDidDisconnectNotification]) resetKeyboard();
                updatePadVisibility();
                refreshFocus();
                [UIMenuSystem.mainSystem setNeedsRebuild];
            }];
    reveal=[UIButton buttonWithType:UIButtonTypeCustom];
    reveal.accessibilityLabel=@"Show pause button";
    reveal.accessibilityIdentifier=@"revealPause";
    reveal.translatesAutoresizingMaskIntoConstraints=NO;
    [reveal addAction:[UIAction actionWithHandler:^(UIAction *a){ revealPauseIcon(); }]
        forControlEvents:UIControlEventTouchUpInside];
    [view addSubview:reveal];
    gear=button(nil,@"pause.fill",NO,^{ of_pause(); });
    gear.accessibilityLabel=@"Pause and settings"; gear.accessibilityIdentifier=@"openSettings";
    gear.translatesAutoresizingMaskIntoConstraints=NO; gear.overrideUserInterfaceStyle=UIUserInterfaceStyleDark;
    [view addSubview:gear];
    [NSLayoutConstraint activateConstraints:@[
        [reveal.centerXAnchor constraintEqualToAnchor:view.centerXAnchor],
        [reveal.topAnchor constraintEqualToAnchor:view.topAnchor],
        [reveal.bottomAnchor constraintEqualToAnchor:view.safeAreaLayoutGuide.topAnchor constant:84],
        [reveal.widthAnchor constraintEqualToConstant:SinnerPauseWidth],
        [gear.centerXAnchor constraintEqualToAnchor:view.centerXAnchor],
        [gear.topAnchor constraintEqualToAnchor:view.safeAreaLayoutGuide.topAnchor constant:10],
        [gear.widthAnchor constraintGreaterThanOrEqualToConstant:58]]];
    playing=NO; hidePauseIcon(); padPrefs(nil); request=1;
    if ([NSUserDefaults.standardUserDefaults boolForKey:@"checkSinnerReleases"]) checkRelease();
}
// UIKit may suspend the app just after Quick Save. Give the atomic
// writer time to finish. Expiry never removes the last published slot.
static UIBackgroundTaskIdentifier saveTask;
static BOOL saveTaskActive;
void sinner_end_save(void) {
    if (!saveTaskActive) return;
    UIBackgroundTaskIdentifier task = saveTask;
    saveTaskActive = NO;
    [UIApplication.sharedApplication endBackgroundTask:task];
}
void sinner_begin_save(void) {
    sinner_end_save();
    NSUInteger token;
    @synchronized (SinnerSaveLibrary.class) { token=++saveGeneration; }
    saveTask = [UIApplication.sharedApplication beginBackgroundTaskWithName:@"Quick Save"
        expirationHandler:^{ if (token==saveGeneration) sinner_end_save(); }];
    saveTaskActive = saveTask != UIBackgroundTaskInvalid;
}
// The frame loop may already be suspended. End the grant as soon as
// the writer finishes syncing, without waiting for a foreground frame.
void sinner_snapshot_written(void) {
    NSUInteger token;
    @synchronized (SinnerSaveLibrary.class) {
        token=saveGeneration;
        pendingReplace=nil;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        if (token==saveGeneration) sinner_end_save();
    });
}
int of_request(void) { return request; }
int of_result(void) { return result; }
const char *of_changes(void) { return changes.UTF8String; }
void of_present(int mode,const char *text,uint32_t packs,bool voices,const char *catalogue,int sigils,
                bool busy,bool benchmark) {
    request=0; result=0; changes=@"";
    selectedImport=nil; selectedSlot=0; permitReplacement(nil); measurement=nil;
    cardBusy=busy; canMeasure=benchmark; measuring=NO; sheetReady=NO;
    UIViewController *host=surface.window.rootViewController;
    if (!host || host.presentedViewController) { request=mode; result=1; return; }
    playing=NO;
    of_release_buttons(); resetKeyboard(); hidePauseIcon(); padView.hidden=YES;
    FaythOptions *vc=[FaythOptions new]; vc.mode=mode; vc.packs=packs; vc.voices=voices;
    vc.sigils=sigils;
    NSMutableArray *bindings=[NSMutableArray array];
    NSMutableDictionary *d=[NSMutableDictionary dictionary];
    for (NSString *line in [@(catalogue) componentsSeparatedByString:@"\n"]) {
        NSArray *entry=[line componentsSeparatedByString:@"\t"];
        if (entry.count==3) { [bindings addObject:entry]; d[entry[0]]=@0; }
    }
    vc.bindings=bindings;
    for (NSString *line in [@(text) componentsSeparatedByString:@"\n"]) {
        NSArray *a=[line componentsSeparatedByString:@"="]; if(a.count==2) d[a[0]]=@([a[1] integerValue]);
    }
    NSUserDefaults *defaults=NSUserDefaults.standardUserDefaults;
    for(NSString *key in deviceKeys()) d[key]=@([defaults boolForKey:key]);
    vc.layouts=[[SinnerLayoutDraft alloc] initWithDefaults:defaults];
    [vc.layouts activate:SinnerAttachedFamily() values:d];
    d[@"displayFilter"]=@(of_filter());
    d[@"displaySync"]=@(of_sync_policy());
    d[@"padOpacity"]=[defaults objectForKey:@"padOpacity"]?:@100;
    if (!SinnerIsRenderHeight(d[@"resolution"])) d[@"autoScale"]=@0;
    int language=[d[@"language"] intValue];
    if(language && !(packs & (1u<<language)) && (language!=2 || (packs>>8)==2)) d[@"language"]=@0;
    d[@"camera"]=@(![d[@"widescreen"] boolValue]?0:([d[@"wide_ten"] boolValue]?1:2));
    vc.values=d; vc.initial=d.copy;
    UINavigationController *nav=[[UINavigationController alloc] initWithRootViewController:vc];
    sheet=nav;
    nav.modalPresentationStyle=UIModalPresentationFormSheet; nav.modalInPresentation=YES;
    nav.preferredContentSize=CGSizeMake(570,824);
    nav.overrideUserInterfaceStyle=UIUserInterfaceStyleDark; nav.navigationBar.tintColor=aqua();
    // Let UIKit finish installing the SDL Metal view before presenting a sheet.
    // The game pumps the run loop while waiting for a result.
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!host.view.window || host.presentedViewController) { request=mode; result=1; return; }
        [host presentViewController:nav animated:YES completion:^{
            sheetReady=YES;
            if (!cardBusy) [vc autoBackupIfNeeded];
            refreshFocus();
            fprintf(stderr,"Glass panel ready mode=%d\n",mode);
        }];
    });
}
