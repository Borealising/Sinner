#import <Foundation/Foundation.h>

// A folder is a complete playthrough. Its card, backups, recovery data and
// quick saves always change together. An empty name means Documents itself.
@interface SinnerSaveFolders : NSObject
@property(nonatomic,copy,readonly) NSString *active;
@property(nonatomic,copy,readonly) NSString *selected;
@property(nonatomic,copy,readonly) NSArray<NSString *> *choices;
+ (instancetype)current;
- (instancetype)initWithDocuments:(NSString *)documents defaults:(NSUserDefaults *)defaults;
- (NSString *)create;
- (BOOL)select:(NSString *)name;
- (NSString *)location:(NSString *)name;
@end

// Called once before the portable player starts any worker threads.
BOOL SinnerPrepareSaveFolder(void);
