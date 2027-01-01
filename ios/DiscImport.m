// Sinner's optional game-free build. The installed disc is private to this app.
// The import owns only its staging file and the validated image in Application Support.
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <CommonCrypto/CommonDigest.h>
#import <errno.h>
#import <fcntl.h>
#import <sys/stat.h>
#import <sys/clonefile.h>
#import <unistd.h>

static const int64_t discBytes = 4598169600LL;
static NSString *const expectedDigest = @"fc4af9f66dbd14bbbf33d14c29e65eb3da10e85b1e514caccf57ded1d8362864";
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

static NSString *digestString(CC_SHA256_CTX *context) {
    unsigned char bytes[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(bytes, context);
    NSMutableString *value = [NSMutableString string];
    for (size_t i = 0; i < sizeof bytes; i++) [value appendFormat:@"%02x", bytes[i]];
    return value;
}

// A synchronous worker on a background queue. Memory use is independent of ISO size.
// A nil staging URL requests verification without copying an existing installation.
static NSString *readDisc(NSURL *input, NSURL *stage, NSProgress *progress, void (^update)(double)) {
    int source = open(input.fileSystemRepresentation, O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (source < 0) return @"Can’t read that file. Make it available locally in Files, then try again.";
    struct stat info;
    if (fstat(source, &info) != 0 || !S_ISREG(info.st_mode) || info.st_size != discBytes) {
        close(source);
        return @"Choose an uncompressed English Europe/Australia PAL ISO (SCES_504.90, 4,598,169,600 bytes).";
    }
    int destination = -1;
    if (stage) {
        // An in-place upgrade can share storage with the player's existing local dump.
        // Hash the private clone itself. Never move or write to Documents/game.iso.
        if ([input.URLByStandardizingPath isEqual:previousDisc().URLByStandardizingPath] &&
            fclonefileat(source, AT_FDCWD, stage.fileSystemRepresentation, CLONE_NOOWNERCOPY) == 0) {
            close(source);
            return readDisc(stage, nil, progress, update);
        }
        NSNumber *space = nil;
        [stage.URLByDeletingLastPathComponent getResourceValue:&space
            forKey:NSURLVolumeAvailableCapacityForImportantUsageKey error:NULL];
        if (space && space.longLongValue < discBytes) {
            close(source);
            return @"There isn’t enough storage. Free up at least 4.6 GB on this iPad and try again.";
        }
        destination = open(stage.fileSystemRepresentation, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
        if (destination < 0) {
            close(source);
            return @"Can’t create the local copy. Check available storage and try again.";
        }
    }

    CC_SHA256_CTX hash;
    CC_SHA256_Init(&hash);
    const size_t block = 2 * 1024 * 1024;
    void *buffer = malloc(block);
    NSString *problem = buffer ? nil : @"Not enough memory. Close other apps and try again.";
    int64_t total = 0;
    int lastPercent = -1;
    while (!problem && total < discBytes && !progress.cancelled) {
        ssize_t size = read(source, buffer, (size_t)MIN((int64_t)block, discBytes - total));
        if (size < 0 && errno == EINTR) continue;
        if (size <= 0) {
            problem = @"Reading stopped early. Check the file and try again.";
            break;
        }
        CC_SHA256_Update(&hash, buffer, (CC_LONG)size);
        if (stage) {
            for (ssize_t n = 0; n < size;) {
                ssize_t done = write(destination, (char *)buffer + n, (size_t)(size - n));
                if (done < 0 && errno == EINTR) continue;
                if (done <= 0) {
                    problem = @"Couldn’t finish copying. Check the free space on your iPad.";
                    break;
                }
                n += done;
            }
        }
        total += size;
        int percent = (int)(100 * total / discBytes);
        if (lastPercent != percent) {
            lastPercent = percent;
            update((double)total / discBytes);
        }
    }
    free(buffer);
    if (!problem && !progress.cancelled &&
        (fstat(source, &info) || info.st_size != discBytes ||
         total != discBytes || ![digestString(&hash) isEqualToString:expectedDigest])) {
        problem = @"The image doesn’t match the tested English PAL disc (SCES_504.90). Check the edition and dump.";
    }
    close(source);
    if (destination >= 0) {
        if (!problem && !progress.cancelled && fsync(destination))
            problem = @"The copy could not be saved. Check available storage.";
        if (close(destination) && !problem)
            problem = @"The copy could not be closed. Check available storage.";
    }
    if (progress.cancelled) return @"Setup cancelled. Your original file and saves are safe.";
    return problem;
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
@property(nonatomic, strong) NSURL *installed;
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
    self.stop = [self button:@"Cancel" icon:@"xmark" action:@selector(cancel) primary:NO];
    self.stop.hidden = YES;
    UIStackView *panel = [[UIStackView alloc] initWithArrangedSubviews:
        @[icon,tag,title,self.message,self.status,self.bar,self.choose,self.existing,self.recheck,self.stop]];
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
    self.installed = [folder URLByAppendingPathComponent:@"english-pal.iso"];
    // A terminated import leaves only this private, never-playable sibling.
    unlink([folder URLByAppendingPathComponent:@"import.partial"].fileSystemRepresentation);
    if ([NSFileManager.defaultManager fileExistsAtPath:self.installed.path]) {
        [self prepare:self.installed importing:NO];
    }
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.sky.frame = self.view.bounds;
}

- (void)recheckInstalled {
    if (!self.presentedViewController) [self prepare:self.installed importing:NO];
}

- (void)importExisting {
    if (!self.presentedViewController) [self prepare:previousDisc() importing:YES];
}

- (void)pick {
    if (self.task || self.presentedViewController) return;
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
    if (self.task || self.starting || !self.installed) return;
    NSURL *stage = copy ? [gameFolder() URLByAppendingPathComponent:@"import.partial"] : nil;
    NSProgress *job = [NSProgress discreteProgressWithTotalUnitCount:discBytes];
    self.task = job;
    self.bar.progress = 0;
    self.bar.hidden = NO;
    self.choose.hidden = YES;
    self.existing.hidden = YES;
    self.recheck.hidden = YES;
    self.stop.hidden = NO;
    self.stop.enabled = YES;
    self.message.text = copy ? @"Copying and checking your disc…" : @"Checking the installed game…";
    self.status.text = @"0%";
    NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        BOOL scoped = copy && [input startAccessingSecurityScopedResource];
        NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
        __block NSString *problem = nil;
        NSError *error = nil;
        // A Files provider can still be downloading or coordinating access
        // before readDisc gets a chance to poll the cancellation flag.
        job.cancellationHandler = ^{ [coordinator cancel]; };
        if (!job.cancelled) [coordinator coordinateReadingItemAtURL:input options:NSFileCoordinatorReadingWithoutChanges
            error:&error byAccessor:^(NSURL *source) {
                problem = readDisc(source, stage, job, ^(double progress) {
                    dispatch_async(dispatch_get_main_queue(), ^{
                        if (self.task != job || job.cancelled) return;
                        self.bar.progress = progress;
                        self.status.text = [NSString stringWithFormat:@"%.0f%%  ·  %.2f of 4.60 GB", 100*progress, (double)discBytes*progress/1e9];
                    });
                });
            }];
        job.cancellationHandler = nil;
        if (scoped) [input stopAccessingSecurityScopedResource];
        if (error) problem = @"Files couldn’t open that item. Try a local copy on your iPad.";
        dispatch_async(dispatch_get_main_queue(), ^{
            if (job.cancelled) problem = @"Setup cancelled. Your original file and saves are safe.";
            if (!problem && stage && rename(stage.fileSystemRepresentation, self.installed.fileSystemRepresentation))
                problem = @"Couldn’t install the verified copy. Check available storage and try again.";
            self.task = nil;
            self.stop.hidden = YES;
            if (problem) {
                if (stage) unlink(stage.fileSystemRepresentation);
                self.choose.hidden = NO;
                // Cancelling verification or a replacement leaves the last installation available.
                self.recheck.hidden = ![NSFileManager.defaultManager fileExistsAtPath:self.installed.path];
                self.existing.hidden = ![NSFileManager.defaultManager isReadableFileAtPath:previousDisc().path];
                self.bar.hidden = YES;
                self.message.text = problem;
                self.status.text = @"English PAL  ·  SCES_504.90";
                return;
            }
            self.starting = YES;
            prepareTime = NSProcessInfo.processInfo.systemUptime - start;
            imported = copy;
            self.message.text = @"Preparing the game and Metal shaders…";
            self.status.text = @"Disc verified  ·  English PAL";
            self.bar.progress = 1;
            setenv("FFX_ISO", self.installed.fileSystemRepresentation, 1);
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
            imported ? "installed" : "reopened", prepareTime, discBytes);
}
