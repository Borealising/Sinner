#import <Foundation/Foundation.h>
@class SinnerLayoutDraft;

// The catalogue comes from the running player, never from the file.
NSData *SinnerEncodeSettings(NSDictionary *values, SinnerLayoutDraft *layouts, NSArray *bindings);
NSDictionary *SinnerDecodeSettings(NSData *data, NSArray *bindings);
NSData *SinnerReadSettingsFile(NSURL *url);
// Validate first. A rejected draft leaves both the current settings and
// every controller family alone. Only Play/Resume persists a staged change.
BOOL SinnerStageSettings(NSDictionary *document, NSMutableDictionary *draft, SinnerLayoutDraft *layouts,
                         NSArray *bindings, BOOL metal, BOOL font, BOOL voices, uint32_t packs);
