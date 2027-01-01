#import <Foundation/Foundation.h>

// Foundation only. No UI or game runtime is needed to exercise file recovery.
typedef NS_ENUM(NSInteger, SinnerSaveOrder) {
    SinnerNewest, SinnerOldest, SinnerSlotNumber, SinnerFavorites
};

// These values also describe the Rust snapshot reader's result.
typedef NS_ENUM(uint8_t, SinnerSaveStatus) {
    SinnerUnreadable = 0, SinnerLayoutOnly = 1, SinnerChecksummed = 2
};
typedef uint8_t (^SinnerSnapshotReader)(NSString *path);
typedef void (^SinnerSaveProgress)(NSUInteger done, NSUInteger total);

@interface SinnerSaveLibrary : NSObject
@property(nonatomic,copy,readonly) NSString *directory;
@property(nonatomic,copy,readonly) NSString *card;
+ (instancetype)current;
- (instancetype)initWithStates:(NSString *)directory card:(NSString *)card;
- (NSArray<NSDictionary *> *)slots:(SinnerSaveOrder)order;
- (NSArray<NSDictionary *> *)recentSlots;
- (BOOL)isCurrent:(NSDictionary *)item;
- (int)publishSnapshot:(NSString *)temporary to:(NSString *)destination replacing:(NSDictionary *)item;
- (BOOL)edit:(NSDictionary *)item name:(NSString *)name favorite:(BOOL)favorite
      locked:(BOOL)locked error:(NSError **)error;

// The recovery copy is committed before a removal or a replacement.
// Restoring always creates a fresh numbered slot.
- (BOOL)archive:(NSDictionary *)item remove:(BOOL)remove error:(NSError **)error;
- (NSArray<NSDictionary *> *)recovered;
- (BOOL)verifyCopy:(NSDictionary *)item error:(NSError **)error;
- (SinnerSaveStatus)checkSnapshot:(NSDictionary *)item reader:(SinnerSnapshotReader)read error:(NSError **)error;
// Read-only, newest first. A latest-only search stops at the first readable
// live snapshot. A full check also covers recovery copies, card and backups.
// Each row has title/status/detail and optionally a snapshot or a backup.
// Cancellation returns nil, never a partial report.
- (NSArray<NSDictionary *> *)checkSaves:(NSProgress *)job latestOnly:(BOOL)latest
                                  reader:(SinnerSnapshotReader)read update:(SinnerSaveProgress)update;
- (NSNumber *)duplicate:(NSDictionary *)item error:(NSError **)error;
- (BOOL)discard:(NSDictionary *)item error:(NSError **)error;
// Exchange files never replace a live slot or card. The caller validates
// the copied snapshot with the same reader used at Quick Load.
- (NSNumber *)importSnapshot:(NSString *)source check:(BOOL (^)(NSString *))check error:(NSError **)error;
- (BOOL)exportSnapshot:(NSDictionary *)item to:(NSString *)target error:(NSError **)error;
- (NSString *)importCard:(NSString *)source error:(NSError **)error;
- (BOOL)exportCard:(NSDictionary *)backup to:(NSString *)target error:(NSError **)error;

// The caller supplies a new temporary folder and removes it after the Files
// picker finishes. Exports are all-or-nothing before presenting the picker.
- (NSArray<NSURL *> *)exportSaves:(NSArray<NSDictionary *> *)slots includeCard:(BOOL)card
                        toFolder:(NSURL *)folder reader:(SinnerSnapshotReader)read
                        progress:(NSProgress *)job error:(NSError **)error;
- (NSDictionary *)importSaves:(NSArray<NSURL *> *)urls reader:(SinnerSnapshotReader)read
                      progress:(NSProgress *)job;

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
