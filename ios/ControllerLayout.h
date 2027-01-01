#import <Foundation/Foundation.h>

typedef NS_ENUM(uint8_t, SinnerPromptFamily) {
    SinnerPlayStation=0, SinnerSwitch=1, SinnerXbox=2, SinnerAutomatic=3
};
SinnerPromptFamily SinnerDetectPad(int type, NSString *name, NSString *bottomSymbol);
NSArray<NSString *> *SinnerButtonNames(void);
uint16_t SinnerButtonBit(NSUInteger index);
NSString *SinnerAssignmentKey(NSUInteger index);
NSDictionary *SinnerControllerDefaults(void);
NSDictionary *SinnerControllerPreferences(NSDictionary *saved);
BOOL SinnerAssign(NSMutableDictionary *draft, NSString *key, NSNumber *target);

// Normalized physical input, before combining it with touch or keyboard.
typedef struct {
    uint16_t to[10];
    int32_t deadZone;
    int16_t trigger;
    uint8_t response;
    uint8_t repeat, vibration, prompts;
    BOOL invertLeftY, invertRightY, swapSticks, eastConfirm, pauseOnDisconnect;
} SinnerController;
SinnerController SinnerLayout(NSDictionary *values);
NSArray<NSString *> *SinnerPhysicalNames(uint8_t prompts);
NSString *SinnerLegend(SinnerController layout, BOOL editing);
NSDictionary *SinnerLayoutSnapshot(NSDictionary *values);
uint16_t SinnerGameButtons(const SinnerController *layout, uint16_t raw);
uint16_t SinnerMenuButtons(const SinnerController *layout, uint16_t raw);
uint8_t SinnerAxis(const SinnerController *layout, int16_t value);
void SinnerSticks(const SinnerController *layout, uint8_t axes[4]);
SinnerController SinnerResolveLayout(SinnerController settings, BOOL connected, SinnerPromptFamily detected);
NSUInteger SinnerSourceButton(SinnerController layout, NSUInteger gameButton);
uint64_t SinnerPromptKey(SinnerController layout);
