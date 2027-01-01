// Sinner's optional game-free build. The installed disc is private to this app.
// The import owns only its staging file and the validated image in Application Support.
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import "DiscInstaller.h"
#import "SaveFolders.h"

static int64_t verifiedBytes;
static NSTimeInterval prepareTime;
static BOOL imported;
static UIWindow *setupWindow;
extern uint32_t sinner_portable(void);

static NSURL *gameFolder(void) {
    NSURL *support = [NSFileManager.defaultManager URLsForDirectory:NSApplicationSupportDirectory
                                                         inDomains:NSUserDomainMask].firstObject;
    return [support URLByAppendingPathComponent:@"Sinner" isDirectory:YES];
}

static NSURL *previousDisc(void) {
    NSURL *documents = [NSFileManager.defaultManager URLsForDirectory:NSDocumentDirectory
                                                           inDomains:NSUserDomainMask].firstObject;
    return [documents URLByAppendingPathComponent:@"game.iso"];
}

@interface SinnerLabel : UILabel
@end
@implementation SinnerLabel
- (CGSize)intrinsicContentSize {
    CGFloat width = self.preferredMaxLayoutWidth ?: 470;
    CGFloat height = [self sizeThatFits:CGSizeMake(width, CGFLOAT_MAX)].height;
    return CGSizeMake(UIViewNoIntrinsicMetric, ceil(height));
}
- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat width = self.bounds.size.width;
    if (width > 0 && fabs(self.preferredMaxLayoutWidth - width) > 0.5)
        self.preferredMaxLayoutWidth = width;
}
@end

@interface SinnerSetup : UIViewController <UIDocumentPickerDelegate>
@property(nonatomic, strong) CAGradientLayer *sky;
@property(nonatomic, strong) UILabel *message;
@property(nonatomic, strong) UILabel *status;
@property(nonatomic, strong) UIProgressView *bar;
@property(nonatomic, strong) UIButton *choose;
@property(nonatomic, strong) UIButton *existing;
@property(nonatomic, strong) UIButton *recheck;
@property(nonatomic, strong) UIButton *stop;
@property(nonatomic, strong) NSProgress *task;
@property(nonatomic, strong) SinnerDiscInstaller *installer;
@property(nonatomic, strong) UIButton *discard;
@property(nonatomic, assign) BOOL starting;
@end

@implementation SinnerSetup
- (UILabel *)label:(NSString *)text style:(UIFontTextStyle)style {
    UILabel *label = [SinnerLabel new];
    label.font = [UIFont preferredFontForTextStyle:style];
    label.adjustsFontForContentSizeCategory = YES;
    label.textColor = UIColor.labelColor;
    label.textAlignment = NSTextAlignmentCenter;
    label.numberOfLines = 0;
    label.lineBreakMode = NSLineBreakByWordWrapping;
    [label setContentCompressionResistancePriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisVertical];
    label.text = text;
    return label;
}

- (UIButton *)button:(NSString *)title icon:(NSString *)icon action:(SEL)action primary:(BOOL)primary {
    UIButtonConfiguration *appearance;
    if (@available(iOS 26.0, *)) {
        appearance = primary ? UIButtonConfiguration.prominentGlassButtonConfiguration :
                               UIButtonConfiguration.glassButtonConfiguration;
    } else {
        appearance = primary ? UIButtonConfiguration.filledButtonConfiguration :
                               UIButtonConfiguration.tintedButtonConfiguration;
    }
    appearance.title = title;
    appearance.cornerStyle = UIButtonConfigurationCornerStyleCapsule;
    appearance.image = [UIImage systemImageNamed:icon];
    appearance.imagePadding = 9;
    if (primary) {
        appearance.baseBackgroundColor = [UIColor colorWithRed:.35 green:.92 blue:.84 alpha:1];
        appearance.baseForegroundColor = [UIColor colorWithRed:.025 green:.10 blue:.16 alpha:1];
    }
    UIButton *button = [UIButton buttonWithConfiguration:appearance primaryAction:nil];
    [button addTarget:self action:action forControlEvents:UIControlEventTouchUpInside];
    [button.heightAnchor constraintGreaterThanOrEqualToConstant:52].active = YES;
    return button;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
    self.view.backgroundColor = [UIColor colorWithRed:.025 green:.10 blue:.16 alpha:1];
    self.sky = [CAGradientLayer layer];
    self.sky.type = kCAGradientLayerRadial;
    self.sky.colors = @[(id)[UIColor colorWithRed:.07 green:.34 blue:.39 alpha:1].CGColor,
                        (id)[UIColor colorWithRed:.025 green:.14 blue:.22 alpha:1].CGColor,
                        (id)[UIColor colorWithRed:.015 green:.05 blue:.10 alpha:1].CGColor];
    self.sky.startPoint = CGPointMake(.5, .12);
    self.sky.endPoint = CGPointMake(1.2, 1.1);
    [self.view.layer addSublayer:self.sky];
    UIScrollView *scroll = [UIScrollView new];
    scroll.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:scroll];
    UILabel *tag = [self label:@"S I N N E R" style:UIFontTextStyleHeadline];
    tag.textColor = [UIColor colorWithRed:.35 green:.92 blue:.84 alpha:1];
    UIImageSymbolConfiguration *size = [UIImageSymbolConfiguration configurationWithPointSize:58 weight:UIImageSymbolWeightLight];
    UIImageView *icon = [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"opticaldisc" withConfiguration:size]];
    icon.contentMode = UIViewContentModeScaleAspectFit;
    icon.tintColor = tag.textColor;
    [icon.heightAnchor constraintEqualToConstant:72].active = YES;
    UILabel *title = [self label:@"Set up your game" style:UIFontTextStyleLargeTitle];
    title.font = [[UIFontMetrics metricsForTextStyle:UIFontTextStyleLargeTitle]
        scaledFontForFont:[UIFont systemFontOfSize:34 weight:UIFontWeightSemibold]];
    self.message = [self label:@"Choose your English PAL ISO.\nSinner builds the game and shaders on this iPad." style:UIFontTextStyleBody];
    self.status = [self label:@"Europe / Australia  ·  SCES_504.90  ·  4.6 GB" style:UIFontTextStyleSubheadline];
    self.status.textColor = [UIColor colorWithWhite:1 alpha:.78];
    self.bar = [[UIProgressView alloc] initWithProgressViewStyle:UIProgressViewStyleDefault];
    self.bar.progressTintColor = tag.textColor;
    self.bar.hidden = YES;
    self.choose = [self button:@"Choose ISO in Files" icon:@"folder" action:@selector(pick) primary:YES];
    self.existing = [self button:@"Import existing game.iso" icon:@"opticaldisc" action:@selector(importExisting) primary:NO];
    self.existing.hidden = ![NSFileManager.defaultManager isReadableFileAtPath:previousDisc().path];
    self.recheck = [self button:@"Recheck installed game" icon:@"arrow.clockwise" action:@selector(recheckInstalled) primary:NO];
    self.recheck.hidden = YES;
    self.discard = [self button:@"Discard Unfinished Copy" icon:@"trash" action:@selector(discardPartial) primary:NO];
    self.discard.hidden = YES;
    self.stop = [self button:@"Cancel" icon:@"xmark" action:@selector(cancel) primary:NO];
    self.stop.hidden = YES;
    UIStackView *panel = [[UIStackView alloc] initWithArrangedSubviews:
        @[icon,tag,title,self.message,self.status,self.bar,self.choose,self.existing,self.recheck,self.discard,self.stop]];
    panel.axis = UILayoutConstraintAxisVertical;
    panel.spacing = 17;
    [panel setCustomSpacing:9 afterView:icon];
    [panel setCustomSpacing:26 afterView:self.status];
    panel.translatesAutoresizingMaskIntoConstraints = NO;
    UIVisualEffect *effect;
    if (@available(iOS 26.0,*)) {
        UIGlassEffect *glass = [UIGlassEffect effectWithStyle:UIGlassEffectStyleRegular];
        glass.interactive = NO;
        effect = glass;
    } else {
        effect = [UIBlurEffect effectWithStyle:UIBlurEffectStyleSystemThinMaterialDark];
    }
    UIVisualEffectView *card = [[UIVisualEffectView alloc] initWithEffect:effect];
    card.layer.cornerCurve = kCACornerCurveContinuous;
    card.layer.cornerRadius = 40;
    card.clipsToBounds = YES;
    card.translatesAutoresizingMaskIntoConstraints = NO;
    [scroll addSubview:card];
    [card.contentView addSubview:panel];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    UILayoutGuide *frame = scroll.frameLayoutGuide;
    UILayoutGuide *content = scroll.contentLayoutGuide;
    NSLayoutConstraint *width = [panel.widthAnchor constraintEqualToConstant:470];
    width.priority = UILayoutPriorityDefaultHigh;
    NSLayoutConstraint *fit = [content.heightAnchor constraintEqualToAnchor:frame.heightAnchor];
    fit.priority = UILayoutPriorityDefaultLow;
    [NSLayoutConstraint activateConstraints:@[
        [scroll.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [scroll.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
        [scroll.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [scroll.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [content.widthAnchor constraintEqualToAnchor:frame.widthAnchor],
        [content.heightAnchor constraintGreaterThanOrEqualToAnchor:frame.heightAnchor],
        [card.centerXAnchor constraintEqualToAnchor:content.centerXAnchor],
        [card.centerYAnchor constraintEqualToAnchor:content.centerYAnchor],
        [card.topAnchor constraintGreaterThanOrEqualToAnchor:content.topAnchor constant:20],
        [card.bottomAnchor constraintLessThanOrEqualToAnchor:content.bottomAnchor constant:-20],
        [card.widthAnchor constraintLessThanOrEqualToAnchor:frame.widthAnchor constant:-32],
        [panel.leadingAnchor constraintEqualToAnchor:card.contentView.leadingAnchor constant:34],
        [panel.trailingAnchor constraintEqualToAnchor:card.contentView.trailingAnchor constant:-34],
        [panel.topAnchor constraintEqualToAnchor:card.contentView.topAnchor constant:36],
        [panel.bottomAnchor constraintEqualToAnchor:card.contentView.bottomAnchor constant:-36],
        width, fit
    ]];
    NSURL *folder = gameFolder();
    NSError *error = nil;
    if (!folder || ![NSFileManager.defaultManager createDirectoryAtURL:folder
                       withIntermediateDirectories:YES attributes:nil error:&error] ||
        ![folder setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:&error]) {
        self.message.text = @"Can’t create the game folder. Check storage and reopen Sinner.";
        self.choose.enabled = NO;
        self.existing.enabled = NO;
        return;
    }
    self.installer = [[SinnerDiscInstaller alloc] initWithFolder:folder];
    if (self.installer.partialBytes) [self showChoices:nil];
    else if ([NSFileManager.defaultManager fileExistsAtPath:self.installer.installed.path])
        [self recheckInstalled];
}

- (void)showChoices:(NSString *)message {
    int64_t bytes = self.installer.partialBytes;
    BOOL complete = bytes == self.installer.length;
    BOOL invalid = bytes < 0 || bytes > self.installer.length;
    self.stop.hidden = self.bar.hidden = YES;
    self.discard.hidden = bytes == 0;
    self.choose.hidden = invalid;
    UIButtonConfiguration *appearance = self.choose.configuration;
    appearance.title = complete ? @"Finish Checking Copy" : bytes ? @"Choose Same ISO to Resume" : @"Choose ISO in Files";
    appearance.image = [UIImage systemImageNamed:complete ? @"checkmark.shield" : @"folder"];
    self.choose.configuration = appearance;
    self.existing.hidden = complete || invalid || ![NSFileManager.defaultManager isReadableFileAtPath:previousDisc().path];
    self.recheck.hidden = ![NSFileManager.defaultManager fileExistsAtPath:self.installer.installed.path];
    if (invalid) {
        self.message.text = message ?: @"This unfinished import can’t be resumed.";
        self.status.text = @"Discard the unfinished copy to start over.";
    } else if (complete) {
        self.message.text = message ?: @"Your copy is ready for a full disc check.";
        self.status.text = @"Copy complete  ·  Verification required";
    } else if (bytes) {
        self.message.text = message ?: @"Import paused. Select the same ISO to check and continue your copy.";
        self.status.text = [NSString stringWithFormat:@"%.2f GB copied  ·  %.2f GB left to copy",
                            bytes / 1e9, (self.installer.length - bytes) / 1e9];
    } else {
        self.message.text = message ?: @"Choose your English PAL ISO.\nSinner builds the game and shaders on this iPad.";
        self.status.text = @"Europe / Australia  ·  SCES_504.90  ·  4.6 GB";
    }
}

- (void)discardPartial {
    if (self.task || self.starting || self.presentedViewController) return;
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"Discard unfinished copy?"
        message:@"The next import will start over. Your original ISO, installed game and saves will stay in place."
        preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"Keep Copy" style:UIAlertActionStyleCancel handler:nil]];
    [alert addAction:[UIAlertAction actionWithTitle:@"Discard" style:UIAlertActionStyleDestructive handler:^(UIAlertAction *a) {
        if (!self.task && !self.starting) [self showChoices:[self.installer discardPartial]];
    }]];
    [self presentViewController:alert animated:YES completion:nil];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.sky.frame = self.view.bounds;
}

- (void)recheckInstalled {
    if (!self.presentedViewController) [self prepare:self.installer.installed importing:NO];
}

- (void)importExisting {
    if (!self.presentedViewController) [self prepare:previousDisc() importing:YES];
}

- (void)pick {
    if (self.task || self.starting || self.presentedViewController) return;
    if (self.installer.partialBytes == self.installer.length) {
        [self prepare:nil importing:YES];
        return;
    }
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc]
        initForOpeningContentTypes:@[UTTypeData] asCopy:NO];
    picker.delegate = self;
    picker.allowsMultipleSelection = NO;
    [self presentViewController:picker animated:YES completion:nil];
}

- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    if (urls.firstObject) [self prepare:urls.firstObject importing:YES];
}

- (void)cancel {
    [self.task cancel];
    self.stop.enabled = NO;
    self.message.text = @"Stopping…";
}

- (void)prepare:(NSURL *)input importing:(BOOL)copy {
    if (self.task || self.starting || !self.installer) return;
    NSProgress *job = [NSProgress discreteProgressWithTotalUnitCount:self.installer.length];
    self.task = job;
    self.bar.progress = 0;
    self.bar.hidden = NO;
    self.choose.hidden = self.existing.hidden = self.recheck.hidden = self.discard.hidden = YES;
    self.stop.hidden = NO;
    self.stop.enabled = YES;
    UIButtonConfiguration *stop = self.stop.configuration;
    stop.title = copy ? @"Pause Import" : @"Cancel";
    stop.image = [UIImage systemImageNamed:copy ? @"pause" : @"xmark"];
    self.stop.configuration = stop;
    self.message.text = copy ? (input ? @"Opening your ISO…" : @"Checking your private copy…") : @"Checking the installed game…";
    self.status.text = @"English PAL  ·  SCES_504.90";
    NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        SinnerDiscUpdate update = ^(SinnerDiscPhase phase, int64_t done, int64_t total) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (self.task != job || job.cancelled) return;
                switch (phase) {
                    case SinnerComparingPrefix: self.message.text = @"Matching the unfinished copy to your ISO…"; break;
                    case SinnerCopyingDisc: self.message.text = @"Copying the disc to this iPad…"; break;
                    case SinnerCheckingDisc: self.message.text = copy ? @"Verifying the entire copy…" : @"Checking the installed game…"; break;
                }
                double progress = (double)done / total;
                self.bar.progress = progress;
                self.status.text = [NSString stringWithFormat:@"%.0f%%  ·  %.2f of %.2f GB", 100*progress, done/1e9, total/1e9];
            });
        };
        __block NSString *problem = nil;
        if (!copy) {
            problem = [self.installer checkInstalled:job update:update];
        } else if (!input) {
            problem = [self.installer stageFrom:nil allowClone:NO progress:job update:update];
        } else {
            BOOL scoped = [input startAccessingSecurityScopedResource];
            BOOL clone = [input.URLByStandardizingPath isEqual:previousDisc().URLByStandardizingPath];
            NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
            NSError *error = nil;
            // Providers can block before the first read. Pause must also cancel that wait.
            job.cancellationHandler = ^{ [coordinator cancel]; };
            if (!job.cancelled) [coordinator coordinateReadingItemAtURL:input options:NSFileCoordinatorReadingWithoutChanges
                error:&error byAccessor:^(NSURL *source) {
                    problem = [self.installer stageFrom:source allowClone:clone progress:job update:update];
                }];
            job.cancellationHandler = nil;
            if (scoped) [input stopAccessingSecurityScopedResource];
            if (error) problem = @"Files couldn’t open that item. Try a local copy on your iPad.";
        }
        dispatch_async(dispatch_get_main_queue(), ^{
            if (job.cancelled) problem = copy && self.installer.partialBytes ? @"Import paused. You can resume here later."
                : @"Setup cancelled. Your original file and saves are safe.";
            if (!problem && copy) problem = [self.installer commit:job];
            self.task = nil;
            self.stop.hidden = YES;
            if (problem) {
                [self showChoices:problem];
                return;
            }
            verifiedBytes = self.installer.length;
            self.starting = YES;
            prepareTime = NSProcessInfo.processInfo.systemUptime - start;
            imported = copy;
            self.message.text = @"Preparing the game in memory…";
            self.status.text = @"Disc verified  ·  English PAL";
            self.bar.progress = 1;
            setenv("FFX_ISO", self.installer.installed.fileSystemRepresentation, 1);
            [self performSelector:@selector(startPlayer) withObject:nil afterDelay:0.1];
        });
    });
}

- (void)sceneReady:(NSNotification *)note {
    [NSNotificationCenter.defaultCenter removeObserver:self name:UISceneDidActivateNotification object:note.object];
    // Finish the scene transition before SDL takes ownership of the window.
    [self performSelector:@selector(startPlayer) withObject:nil afterDelay:0];
}

- (void)startPlayer {
    if (!setupWindow || !self.starting) return;
    if (setupWindow.windowScene.activationState != UISceneActivationStateForegroundActive) {
        // An overlay or a locked screen can leave a verified disc waiting.
        // Resume on activation without polling or repeating the import.
        self.message.text = @"Return to Sinner to finish setup.";
        self.status.text = @"Disc verified  ·  Waiting for Sinner to be active";
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(sceneReady:)
            name:UISceneDidActivateNotification object:setupWindow.windowScene];
        return;
    }
    if (!SinnerPrepareSaveFolder()) {
        // A folder moved or replaced in Files must never silently redirect
        // new progress to another card. Do not repeat disc setup on retry.
        UIAlertController *alert=[UIAlertController alertControllerWithTitle:@"Save folder unavailable"
            message:@"Restore your folder in Files and retry, or choose the original Sinner folder. Your saves will stay in place."
            preferredStyle:UIAlertControllerStyleAlert];
        __weak typeof(self) owner=self;
        [alert addAction:[UIAlertAction actionWithTitle:@"Try Again" style:UIAlertActionStyleCancel
            handler:^(UIAlertAction *action) { [owner performSelector:@selector(startPlayer) withObject:nil afterDelay:0.3]; }]];
        if ([SinnerSaveFolders.current location:@""]) {
            [alert addAction:[UIAlertAction actionWithTitle:@"Use Original Folder" style:UIAlertActionStyleDefault
                handler:^(UIAlertAction *action) {
                    [SinnerSaveFolders.current select:@""];
                    [owner performSelector:@selector(startPlayer) withObject:nil afterDelay:0.3];
                }]];
        }
        [self presentViewController:alert animated:YES completion:nil];
        return;
    }
    self.starting = NO;
    setupWindow.hidden = YES;
    setupWindow.rootViewController = nil;
    setupWindow = nil;
    id delegate = UIApplication.sharedApplication.delegate;
    [delegate performSelector:NSSelectorFromString(@"postFinishLaunch") withObject:nil afterDelay:0];
}
@end

void SinnerBeginSetup(UIWindowScene *scene) {
    // This symbol is absent from a translated library, so a stale link fails.
    if (sinner_portable() != 1) return;
    setupWindow = [[UIWindow alloc] initWithWindowScene:scene];
    setupWindow.rootViewController = [SinnerSetup new];
    [setupWindow makeKeyAndVisible];
}

void SinnerLogPreparation(void) {
    fprintf(stderr, "IMPORT English PAL %s, %.3f s, %lld bytes verified\n",
            imported ? "installed" : "reopened", prepareTime, verifiedBytes);
}
