#import "GlassFocus.h"
@class SinnerLayoutDraft;

// Shared by the startup and pause sheets. Each child edits the same settings
// draft. File operations have their own explicit controls and confirmations.
UIButton *SinnerAction(NSString *title, NSString *icon, NSString *key, BOOL primary, void(^tap)(void));
UIStackView *SinnerPair(UIView *left, UIView *right);
void SinnerDescribeGraphics(UIButton *action, NSString *text);
BOOL SinnerStorageBusy(void);
void SinnerCancelSaveJob(void);

@interface SinnerMeter : NSObject
- (void)sample:(uint16_t)raw axes:(const int16_t *)axes;
@end

@interface FaythOptions : UIViewController
@property(nonatomic,strong) SinnerMeter *meter;
@property(nonatomic,strong) SinnerLayoutDraft *layouts;
@property(nonatomic,weak) UILabel *vibrationStatus;
@property(nonatomic) uint8_t pendingVibration;
@property(nonatomic,strong) NSMutableDictionary<NSString*,NSNumber*> *values;
@property(nonatomic,copy) NSDictionary *initial;
@property(nonatomic,strong) UIStackView *body;
@property(nonatomic,strong) UIScrollView *scroll;
@property int page, mode;
@property(nonatomic,strong) NSNumber *lastHeight;
@property uint32_t packs;
@property BOOL voices;
@property(nonatomic,copy) NSArray<NSArray<NSString *> *> *bindings; // key, title, category
@property(nonatomic,copy) NSArray<NSString *> *editingBinding;
@property uint16_t draft;
@property int sigils; // -1 when inventory is unavailable
@property(nonatomic,strong) GlassFocus *focus;
@property(nonatomic,strong) UILabel *legend;
@property(nonatomic,weak) UILabel *controllerHint;
@property(nonatomic,copy) NSString *panelTitle;
@property(nonatomic,copy) void (^content)(FaythOptions *page);
@property(nonatomic) NSUInteger limit;
@property(nonatomic) BOOL confirmation;
- (void)controller:(SinnerPad)command;
@property(nonatomic) NSInteger saveOrder;
@property(nonatomic,strong) NSURL *exchangeFolder;
@property(nonatomic) BOOL importingCard;
@property(nonatomic,weak) UIDocumentPickerViewController *settingsPicker;
@property(nonatomic) BOOL reloadOnReturn, controllerPage;
@property(nonatomic,copy) NSString *backupWarning;
- (void)done;
- (void)render;
- (void)finish:(int)action;
- (void)finishSave:(int)action item:(NSDictionary *)item;
- (void)open:(int)page;
- (void)showPanel:(NSString *)title content:(void (^)(FaythOptions *page))content;
- (void)confirm:(NSString *)title message:(NSString *)message action:(NSString *)verb perform:(void (^)(void))perform;
- (void)notice:(NSString *)title message:(NSString *)message;
- (UIStackView *)card:(NSString *)heading;
- (void)note:(NSString *)text in:(UIStackView *)s;
- (UILabel *)row:(NSString *)title control:(UIView *)v in:(UIStackView *)s;
- (void)change:(NSString *)key to:(NSNumber *)v;
- (UISwitch *)toggle:(NSString *)key title:(NSString *)title in:(UIStackView *)s;
- (void)segments:(NSString *)key title:(NSString *)title values:(NSArray *)numbers labels:(NSArray *)titles in:(UIStackView *)s;
- (UIButton *)menu:(NSString *)key title:(NSString *)title values:(NSArray *)numbers labels:(NSArray *)titles in:(UIStackView *)s;
@end

@interface FaythOptions (SettingsTransfer)
- (void)openSettingsTransfer;
@end

@interface FaythOptions (SavePanels)
- (void)autoBackupIfNeeded;
- (void)openCard;
- (UIButton *)latestButton;
- (UIButton *)recentSavesButton;
- (void)renderSaves;
@end

@interface FaythOptions (ProfilePanels)
- (void)addProfiles:(BOOL)controller to:(UIStackView *)stack;
@end

@interface FaythOptions (GraphicsPanels)
- (BOOL)applyDisplay:(NSDictionary *)settings;
- (UIButton *)presetsButton;
@end

@interface FaythOptions (ControllerPanels)
- (void)openController;
@end
