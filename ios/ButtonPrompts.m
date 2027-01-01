#import "ButtonPrompts.h"

// SDL2 supplies the symbols for the same device that reads the buttons.
// Do not choose an arbitrary GCController from the list of paired devices.
// Apple symbol names are copied immediately because SDL reuses its buffer.
extern int SDL_GameControllerGetType(void *);
extern const char *SDL_GameControllerName(void *);
extern const char *SDL_GameControllerGetAppleSFSymbolsNameForButton(void *,int);
extern const char *SDL_GameControllerGetAppleSFSymbolsNameForAxis(void *,int);
static BOOL connected;
static int padType;
static SinnerPromptFamily family;
static SinnerPromptFamily identified=SinnerAutomatic;
SinnerPromptFamily SinnerAttachedFamily(void) { return identified; }
static NSMutableDictionary<NSNumber *,NSString *> *symbols;
void SinnerAttachPrompts(void *gamepad) {
    connected=gamepad!=NULL;
    family=SinnerPlayStation;
    identified=SinnerAutomatic;
    padType=0;
    symbols=nil;
    if (!connected) return;
    symbols=[NSMutableDictionary dictionary];
    const int buttons[]={7,8,-1,-1,9,10,3,1,0,2};
    for (int i=0;i<10;i++) {
        const char *symbol=buttons[i]<0?SDL_GameControllerGetAppleSFSymbolsNameForAxis(gamepad,i+2):
            SDL_GameControllerGetAppleSFSymbolsNameForButton(gamepad,buttons[i]);
        if (symbol && *symbol) symbols[@(i)]=[NSString stringWithUTF8String:symbol];
    }
    const char *name=SDL_GameControllerName(gamepad);
    padType=SDL_GameControllerGetType(gamepad);
    NSString *controllerName=name?[NSString stringWithUTF8String:name]:nil;
    identified=SinnerKnownFamily(padType,controllerName);
    family=SinnerDetectPad(padType,controllerName,symbols[@8]);
}
SinnerController SinnerPromptLayout(SinnerController settings) {
    return SinnerResolveLayout(settings,connected,family);
}
SinnerController SinnerEditorLayout(SinnerController settings) {
    // An offline player can still preview and configure a saved layout.
    return SinnerResolveLayout(settings,YES,family);
}
NSString *SinnerPromptStyleName(uint8_t style) {
    return style==SinnerAutomatic?@"Automatic":style==SinnerXbox?@"Xbox":style==SinnerSwitch?@"Switch":@"PlayStation";
}
// Static UTF-8 literals are safe for the game's cached startup hint.
const char *SinnerPauseButton(uint8_t style) {
    if (style==SinnerSwitch) return "−";
    if (style==SinnerXbox) return padType==1?"Back":"View";
    if (padType==7) return "Create";
    if (padType==4) return "Share";
    return "Select";
}
const char *SinnerStartButton(uint8_t style) {
    if (style==SinnerSwitch) return "+";
    if (style==SinnerXbox) return padType==1?"Start":"Menu";
    return padType==4 || padType==7?"Options":"Start";
}
NSString *SinnerMenuHelp(SinnerController settings) {
    SinnerController c=SinnerPromptLayout(settings);
    NSArray *names=SinnerPhysicalNames(c.prompts);
    NSString *pause=@(SinnerPauseButton(c.prompts));
    NSString *start=@(SinnerStartButton(c.prompts));
    return [NSString stringWithFormat:@"%@ opens or resumes Glass. %@ stays in the game and skips the opening logos. Use touch Select or Space for battle help.\n\nUse the D-pad or left stick to move. %@ chooses, %@ goes back, and %@ / %@ move five items. %@ applies a shortcut or reverts edits on the main panel.",
        pause,start,names[c.eastConfirm?7:8],names[c.eastConfirm?8:7],names[4],names[5],names[6]];
}

static NSAttributedString *icon(UILabel *label, SinnerController c, NSUInteger physical) {
    if (!connected || family!=c.prompts) return nil;
    NSString *symbol=symbols[@(physical)];
    if (!symbol.length) return nil;
    // A few drivers publish a generic ABXY symbol for Nintendo hardware.
    // Never show a glyph that contradicts the physical button's name.
    if (physical>=6) {
        NSString *name=c.prompts==SinnerPlayStation?@[@"triangle",@"circle",@"xmark",@"square"][physical-6]:
            [SinnerPhysicalNames(c.prompts)[physical] lowercaseString];
        if (![[symbol componentsSeparatedByString:@"."].firstObject isEqual:name]) return nil;
    }
    UIImage *image=[UIImage systemImageNamed:symbol withConfiguration:
        [UIImageSymbolConfiguration configurationWithFont:label.font]];
    if (!image) return nil;
    image=[image imageWithTintColor:label.textColor renderingMode:UIImageRenderingModeAlwaysOriginal];
    return [NSAttributedString attributedStringWithAttachment:[NSTextAttachment textAttachmentWithImage:image]];
}

void SinnerSetLegend(UILabel *label, SinnerController settings, BOOL editing) {
    SinnerController c=SinnerPromptLayout(settings);
    NSString *fallback=SinnerLegend(c,editing);
    NSArray *names=SinnerPhysicalNames(c.prompts);
    NSUInteger choices[]={c.eastConfirm?7:8,6,c.eastConfirm?8:7};
    NSArray *actions=editing?@[@" Toggle    ",@" Done    ",@" Cancel"]:@[@" Choose    ",@"",@" Back"];
    NSString *prefix=editing?@"↑↓ Move    ":@"↑↓ Move    ←→ Adjust    ";
    NSDictionary *style=@{NSFontAttributeName:label.font,NSForegroundColorAttributeName:label.textColor};
    NSMutableAttributedString *shown=[[NSMutableAttributedString alloc] initWithString:prefix attributes:style];
    NSMutableString *spoken=[NSMutableString stringWithString:prefix];
    BOOL hasImage=NO;
    for (int i=0;i<3;i++) {
        if (![actions[i] length]) continue;
        NSString *name=names[choices[i]];
        NSAttributedString *image=icon(label,c,choices[i]);
        hasImage|=image!=nil;
        [shown appendAttributedString:image?:[[NSAttributedString alloc] initWithString:name attributes:style]];
        [shown appendAttributedString:[[NSAttributedString alloc] initWithString:actions[i] attributes:style]];
        [spoken appendFormat:@"%@%@",name,actions[i]];
    }
    if (hasImage) label.attributedText=shown;
    else label.text=fallback;
    label.accessibilityLabel=spoken;
}
void SinnerSetButtonLabel(UILabel *label, SinnerController settings, NSUInteger gameButton) {
    SinnerController c=SinnerPromptLayout(settings);
    NSUInteger position=SinnerSourceButton(c,gameButton);
    NSAttributedString *image=icon(label,c,position);
    if (image) {
        NSMutableAttributedString *line=image.mutableCopy;
        [line appendAttributedString:[[NSAttributedString alloc] initWithString:[@"  " stringByAppendingString:label.text]
            attributes:@{NSFontAttributeName:label.font,NSForegroundColorAttributeName:label.textColor}]];
        label.accessibilityLabel=label.text;
        label.attributedText=line;
    }
}
