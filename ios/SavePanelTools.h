#import "GlassPage.h"
#import "SaveLibrary.h"

extern uint8_t sinner_check_snapshot(const char *path);
static SinnerSnapshotReader snapshotReader = ^uint8_t(NSString *path) {
    return sinner_check_snapshot(path.fileSystemRepresentation);
};
static NSString *bytes(unsigned long long length) {
    return [NSByteCountFormatter stringFromByteCount:(long long)length countStyle:NSByteCountFormatterCountStyleFile];
}
static void subtitle(UIButton *button, NSString *text) {
    UIButtonConfiguration *config=button.configuration;
    config.subtitle=text;
    config.titleAlignment=UIButtonConfigurationTitleAlignmentLeading;
    button.configuration=config;
}
static NSString *checkedSave(SinnerSaveLibrary *lib, NSDictionary *item, NSError **error) {
    SinnerSaveStatus check=[lib checkSnapshot:item reader:snapshotReader error:error];
    if (check==SinnerUnreadable) return nil;
    return check==SinnerChecksummed?@"File layout and saved checksum match. Gameplay has not been tested.":
        @"File layout passed. This save has no internal checksum, so some damage may go undetected.";
}

@interface FaythOptions (SaveTransfers) <UIDocumentPickerDelegate>
- (void)clearExchange;
- (void)presentExport:(NSArray<NSURL *> *)files;
- (UIButton *)exportButton;
- (void)importFile:(BOOL)card;
- (void)exportItem:(NSDictionary *)item card:(BOOL)card;
@end

@interface FaythOptions (SaveWork)
- (void)storage:(NSString *)title work:(NSString *(^)(NSError **error))work
       finished:(void (^)(NSString *outcome, NSString *failure))finished;
- (void)storage:(NSString *)title progress:(NSProgress *)job stop:(NSString *)stop
           work:(NSString *(^)(NSError **error))work
       finished:(void (^)(NSString *outcome, NSString *failure))finished;
- (void)returnWithTitle:(NSString *)title message:(NSString *)message;
@end
