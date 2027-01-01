#import <UIKit/UIKit.h>
#import <AVFoundation/AVFoundation.h>
extern int SDL_UIKitRunApp(int, char **, int (*)(int,char **));
extern void openfayth_run(void);
static int play(int argc,char **argv) {
    @autoreleasepool {
        NSString *folder = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
        if (chdir(folder.fileSystemRepresentation)) return 1;
        freopen("session.log","w",stderr);
        setbuf(stderr,NULL);
        dup2(fileno(stderr),STDOUT_FILENO); setbuf(stdout,NULL);
        NSDictionary *bundle = NSBundle.mainBundle.infoDictionary;
        fprintf(stderr,"%s %s (build %s)\n",[bundle[@"CFBundleDisplayName"] UTF8String],
                [bundle[@"CFBundleShortVersionString"] UTF8String],[bundle[@"CFBundleVersion"] UTF8String]);
#if SINNER_PORTABLE
        extern void SinnerLogPreparation(void);
        if (!getenv("FFX_ISO")) return 2;
        SinnerLogPreparation();
#else
        if(access("game.iso",R_OK)) {fprintf(stderr,"Missing Documents/game.iso\n"); return 2;}
        setenv("FFX_ISO",[folder stringByAppendingPathComponent:@"game.iso"].fileSystemRepresentation,1);
#endif
        // SDL treats a resizable window as supporting portrait too. Its
        // legacy status-bar check can then swap a landscape view's axes.
        // Match the two orientations advertised by Info.plist.
        setenv("SDL_IOS_ORIENTATIONS","LandscapeLeft LandscapeRight",1);
        setenv("FFX_PLAY_FULLSCREEN","1",1);
        setenv("FFX_PLAY_STATS_STDOUT","1",1);
        // A state reload needs a fresh process. Consume the request only once.
        NSString *path = [NSString stringWithContentsOfFile:@"resume.txt" encoding:NSUTF8StringEncoding error:NULL];
        if (path) {
            unlink("resume.txt");
            // Old relative resume requests belong only to the original card.
            if (getenv("FFX_STATES") || getenv("FFX_MC_DIR")) path=nil;
            if ([path hasPrefix:@"states/"] && ![path.pathComponents containsObject:@".."] && !access(path.fileSystemRepresentation,R_OK))
                setenv("FFX_SNAPSHOT_LOAD",path.fileSystemRepresentation,1);
        }
        setenv("RUST_BACKTRACE","1",1);
        openfayth_run();
        return 0;
    }
}
int main(int argc,char **argv) { return SDL_UIKitRunApp(argc,argv,play); }

extern void SDL_ShowWindow(void *);
extern void *SDL_Metal_CreateView(void *);
extern void *SDL_Metal_GetLayer(void *);
static void *metalLayer;
extern void of_attach(UIView *,UIView *);
extern void of_pause(void);
extern void sinner_audio_services_reset(void);

// SDL handles AudioQueue interruptions. Stop the game as well, and let the
// player decide when to resume after losing an output such as headphones.
static void observeAudioSession(void) {
    NSNotificationCenter *center=NSNotificationCenter.defaultCenter;
    void (^pause)(void)=^{ dispatch_async(dispatch_get_main_queue(), ^{ of_pause(); }); };
    [center addObserverForName:AVAudioSessionRouteChangeNotification object:nil queue:nil usingBlock:^(NSNotification *n){
        if ([n.userInfo[AVAudioSessionRouteChangeReasonKey] unsignedIntegerValue]==AVAudioSessionRouteChangeReasonOldDeviceUnavailable) pause();
    }];
    [center addObserverForName:AVAudioSessionMediaServicesWereLostNotification object:nil queue:nil usingBlock:^(NSNotification *n){
        pause();
    }];
    [center addObserverForName:AVAudioSessionMediaServicesWereResetNotification object:nil queue:nil usingBlock:^(NSNotification *n){
        sinner_audio_services_reset();
        pause();
    }];
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 270000
    if (@available(iOS 27.0,*)) {
        [center addObserverForName:AVAudioSessionDidBecomeInactiveNotification object:nil queue:nil usingBlock:^(NSNotification *n){
            AVAudioSessionDeactivationContext *context=n.userInfo[AVAudioSessionDeactivationContextKey];
            if (context.source==AVAudioSessionDeactivationSourceSystem) pause();
        }];
        return;
    }
#endif
#if __IPHONE_OS_VERSION_MIN_REQUIRED < 270000
    [center addObserverForName:AVAudioSessionInterruptionNotification object:nil queue:nil usingBlock:^(NSNotification *n){
        if ([n.userInfo[AVAudioSessionInterruptionTypeKey] unsignedIntegerValue]==AVAudioSessionInterruptionTypeBegan) pause();
    }];
#endif
}
extern UIView *of_pad(CGRect);
extern void of_pad_geometry_changed(UIWindowScene *);
extern void of_sync_window(UIWindowScene *);
void *ios_layer(void) { return metalLayer; }
void *ios_view(void *window) {
    static void *view;
    if (!view) {
        view=SDL_Metal_CreateView(window);
        if (!view) return NULL;
        metalLayer=SDL_Metal_GetLayer(view);
        UIView *v=(__bridge UIView *)view;
        UIView *controls=of_pad(v.bounds);
        [v addSubview:controls];
        of_attach(v,controls);
        observeAudioSession();
        SDL_ShowWindow(window);
        of_sync_window(v.window.windowScene);
        fprintf(stderr,"Metal view %.0fx%.0f\n",v.bounds.size.width,v.bounds.size.height);
    }
    return view;
}

static UIWindowScene *currentScene;
UIWindowScene *FaythWindowScene(void) { return currentScene; }

@interface FaythSceneDelegate : UIResponder<UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end
@implementation FaythSceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    currentScene = (UIWindowScene *)scene;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
#if SINNER_PORTABLE
        extern void SinnerBeginSetup(UIWindowScene *);
        SinnerBeginSetup(currentScene);
#else
        id delegate = UIApplication.sharedApplication.delegate;
        [delegate performSelector:NSSelectorFromString(@"postFinishLaunch") withObject:nil afterDelay:0];
#endif
    });
}
// UIKit can deliver the new scene geometry before sizing the SDL root view.
// A landscape flip also needs to release held touches if the size is unchanged.
- (void)updateGameWindow:(UIWindowScene *)scene {
    of_pad_geometry_changed(scene);
    dispatch_async(dispatch_get_main_queue(), ^{ of_sync_window(scene); });
}
- (void)sceneDidBecomeActive:(UIScene *)scene {
    [self updateGameWindow:(UIWindowScene *)scene];
}
- (void)windowScene:(UIWindowScene *)scene didUpdateCoordinateSpace:(id<UICoordinateSpace>)space
        interfaceOrientation:(UIInterfaceOrientation)orientation traitCollection:(UITraitCollection *)traits {
    [self updateGameWindow:scene];
}
- (void)windowScene:(UIWindowScene *)scene didUpdateEffectiveGeometry:(UIWindowSceneGeometry *)previous API_AVAILABLE(ios(26.0)) {
    [self updateGameWindow:scene];
}
- (void)sceneWillResignActive:(UIScene *)scene { of_pause(); }
@end
