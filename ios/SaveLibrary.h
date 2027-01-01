#import <Foundation/Foundation.h>

// Foundation only. No UI or game runtime is needed to exercise file recovery.
typedef NS_ENUM(NSInteger, SinnerSaveOrder) {
    SinnerNewest, SinnerOldest, SinnerSlotNumber, SinnerFavorites
};

@interface SinnerSaveLibrary : NSObject
@property(nonatomic,copy,readonly) NSString *directory;
@property(nonatomic,copy,readonly) NSString *card;
+ (instancetype)current;
- (instancetype)initWithStates:(NSString *)directory card:(NSString *)card;
- (NSArray<NSDictionary *> *)slots:(SinnerSaveOrder)order;
- (BOOL)isCurrent:(NSDictionary *)item;
- (int)publishSnapshot:(NSString *)temporary to:(NSString *)destination replacing:(NSDictionary *)item;
- (BOOL)edit:(NSDictionary *)item name:(NSString *)name favorite:(BOOL)favorite
      locked:(BOOL)locked error:(NSError **)error;

// The recovery copy is committed before a removal or a replacement.
// Restoring always creates a fresh numbered slot.
- (BOOL)archive:(NSDictionary *)item remove:(BOOL)remove error:(NSError **)error;
- (NSArray<NSDictionary *> *)recovered;
- (BOOL)verifyCopy:(NSDictionary *)item error:(NSError **)error;
- (NSNumber *)duplicate:(NSDictionary *)item error:(NSError **)error;
- (BOOL)discard:(NSDictionary *)item error:(NSError **)error;
// Exchange files never replace a live slot or card. The caller validates
// the copied snapshot with the same reader used at Quick Load.
- (NSNumber *)importSnapshot:(NSString *)source check:(BOOL (^)(NSString *))check error:(NSError **)error;
- (BOOL)exportSnapshot:(NSDictionary *)item to:(NSString *)target error:(NSError **)error;
- (NSString *)importCard:(NSString *)source error:(NSError **)error;
- (BOOL)exportCard:(NSDictionary *)backup to:(NSString *)target error:(NSError **)error;

// Only activate a card from the startup panel, before the game touches it.
- (NSArray<NSDictionary *> *)cardBackups;
- (NSDictionary *)cardSummary;
- (NSString *)backupCard:(BOOL)automatic error:(NSError **)error;
- (BOOL)verifyCard:(NSDictionary *)backup error:(NSError **)error;
- (NSString *)restoreCard:(NSDictionary *)backup error:(NSError **)error;
// Compare against the live card, then confirm the slot again at commit.
// Never renumber an in-game save. The contents belong to that slot.
- (NSArray<NSDictionary *> *)slotsInBackup:(NSDictionary *)backup error:(NSError **)error;
- (NSString *)restoreCard:(NSDictionary *)backup selecting:(NSDictionary *)selection error:(NSError **)error;
- (BOOL)discardCard:(NSDictionary *)backup error:(NSError **)error;
@end
