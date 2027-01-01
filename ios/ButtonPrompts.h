#import <UIKit/UIKit.h>
#import "ControllerLayout.h"

// Called on the UIKit/SDL thread when the open controller changes.
void SinnerAttachPrompts(void *gamepad);
SinnerPromptFamily SinnerAttachedFamily(void);
SinnerController SinnerPromptLayout(SinnerController settings);
SinnerController SinnerEditorLayout(SinnerController settings);
NSString *SinnerPromptStyleName(uint8_t style);
const char *SinnerPauseButton(uint8_t style);
const char *SinnerStartButton(uint8_t style);
NSString *SinnerMenuHelp(SinnerController settings);
void SinnerSetLegend(UILabel *label, SinnerController settings, BOOL editing);
void SinnerSetButtonLabel(UILabel *label, SinnerController settings, NSUInteger gameButton);
