#import <Foundation/Foundation.h>

// Even internal heights keep all of the image inside the display.
// 416 and 832 are reserved for the two exact, non-square-pixel scales.
BOOL SinnerIsRenderHeight(id value);
NSInteger SinnerDisplayHeight(NSInteger width, NSInteger height, NSDictionary *values);
NSArray<NSNumber *> *SinnerRenderHeights(NSInteger native, NSNumber *current);
NSString *SinnerRenderLabel(NSNumber *height, NSInteger native);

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
