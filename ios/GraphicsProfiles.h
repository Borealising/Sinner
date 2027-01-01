#import <Foundation/Foundation.h>

// Built-ins tune workload. Only a personal profile or a framing choice
// changes the shape of the view. Invalid preferences cannot inject settings.
NSArray<NSDictionary *> *SinnerPresets(NSInteger maximumHz);
NSArray<NSDictionary *> *SinnerFraming(void);
NSDictionary *SinnerGraphicsSnapshot(NSDictionary *values);
BOOL SinnerApplyGraphics(NSMutableDictionary *draft, NSDictionary *settings, BOOL metalFX);
NSString *SinnerGraphicsTarget(NSDictionary *settings);
NSString *SinnerPresetSubtitle(NSDictionary *preset);
NSString *SinnerGraphicsSummary(NSDictionary *settings);
NSString *SinnerGraphicsLabel(NSDictionary *draft, NSInteger maximumHz);
NSString *SinnerFramingLabel(NSDictionary *settings);
