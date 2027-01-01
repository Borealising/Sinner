#import "ControllerLayout.h"

// The order is shared by the PS2 shortcut editor and the physical pad editor.
// No physical binding can turn a gameplay button into Select, Start or a D-pad.
NSArray<NSString *> *SinnerButtonNames(void) {
    return @[@"L3",@"R3",@"L2",@"R2",@"L1",@"R1",@"Triangle",@"Circle",@"Cross",@"Square"];
}
// Physical labels describe positions on the pad. The game and shortcut
// editor still use PS2 names, independently of the remapping and legend.
NSArray<NSString *> *SinnerPhysicalNames(uint8_t prompts) {
    switch (prompts) {
        case 1: return @[@"L3",@"R3",@"ZL",@"ZR",@"L",@"R",@"X",@"A",@"B",@"Y"];
        case 2: return @[@"LS",@"RS",@"LT",@"RT",@"LB",@"RB",@"Y",@"B",@"A",@"X"];
        default: return SinnerButtonNames();
    }
}
NSString *SinnerLegend(SinnerController c, BOOL editing) {
    if (c.prompts==SinnerAutomatic) c.prompts=SinnerPlayStation;
    NSArray *names=SinnerPhysicalNames(c.prompts);
    NSString *bottom=c.prompts?names[8]:@"×";
    NSString *right=c.prompts?names[7]:@"○";
    NSString *top=c.prompts?names[6]:@"△";
    NSString *choose=c.eastConfirm?right:bottom;
    NSString *back=c.eastConfirm?bottom:right;
    return editing?[NSString stringWithFormat:@"↑↓ Move    %@ Toggle    %@ Done    %@ Cancel",choose,top,back]:
                   [NSString stringWithFormat:@"↑↓ Move    ←→ Adjust    %@ Choose    %@ Back",choose,back];
}
uint16_t SinnerButtonBit(NSUInteger index) {
    if (index>=10) return 0;
    return 1u << (index<2?index+1:index+6);
}
NSString *SinnerAssignmentKey(NSUInteger index) {
    return [NSString stringWithFormat:@"padTo%lu",(unsigned long)index];
}
NSDictionary *SinnerControllerDefaults(void) {
    static NSDictionary *settings;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSMutableDictionary *d=[@{
            @"padDeadZone":@12,@"padTrigger":@25,@"padResponse":@0,@"padRepeat":@0,
            @"padInvertLeftY":@0,@"padInvertRightY":@0,@"padSwapSticks":@0,
            @"padMenuEast":@0,@"padDisconnect":@1,@"padVibration":@0,@"padPrompts":@(SinnerAutomatic)
        } mutableCopy];
        for (NSUInteger i=0;i<10;i++) d[SinnerAssignmentKey(i)]=@(i);
        settings=d.copy;
    });
    return settings;
}
NSDictionary *SinnerControllerPreferences(NSDictionary *saved) {
    NSMutableDictionary *result=SinnerControllerDefaults().mutableCopy;
    NSArray *flag=@[@0,@1];
    NSDictionary *legal=@{
        @"padDeadZone":@[@0,@5,@12,@18,@25,@35],@"padTrigger":@[@10,@25,@50,@75],
        @"padResponse":@[@0,@1,@2],@"padRepeat":@[@0,@1,@2,@3],
        @"padInvertLeftY":flag,@"padInvertRightY":flag,@"padSwapSticks":flag,
        @"padMenuEast":flag,@"padDisconnect":flag,@"padVibration":@[@0,@25,@50,@75,@100],@"padPrompts":@[@0,@1,@2,@3]
    };
    for (NSString *key in legal) {
        id value=saved[key];
        if ([value isKindOfClass:NSNumber.class] && [legal[key] containsObject:value]) result[key]=value;
    }
    // A malformed or partially written permutation falls back as a unit.
    NSMutableDictionary *map=[NSMutableDictionary dictionary];
    for (NSUInteger i=0;i<10;i++) {
        NSString *key=SinnerAssignmentKey(i);
        NSNumber *value=saved[key]?:result[key];
        if (![value isKindOfClass:NSNumber.class] || value.unsignedIntegerValue>=10 ||
            ![value isEqual:@(value.unsignedIntegerValue)] || [map.allValues containsObject:value]) return result;
        map[key]=value;
    }
    [result addEntriesFromDictionary:map];
    return result;
}
// Saved layouts contain only the gamepad settings. Reject a damaged
// layout as a unit instead of partially applying it over a player's draft.
NSDictionary *SinnerLayoutSnapshot(NSDictionary *values) {
    if (![values isKindOfClass:NSDictionary.class]) return nil;
    NSDictionary *clean=SinnerControllerPreferences(values);
    for (NSString *key in clean) if (![clean[key] isEqual:values[key]]) return nil;
    return clean;
}
BOOL SinnerAssign(NSMutableDictionary *draft, NSString *key, NSNumber *target) {
    if (![key hasPrefix:@"padTo"] || !SinnerControllerDefaults()[key]) return NO;
    for (NSUInteger i=0;i<10;i++) {
        NSString *other=SinnerAssignmentKey(i);
        if ([draft[other] isEqual:target]) {
            draft[other]=draft[key];
            draft[key]=target;
            return YES;
        }
    }
    return NO;
}
SinnerController SinnerLayout(NSDictionary *values) {
    NSDictionary *p=SinnerControllerPreferences(values);
    SinnerController c={0};
    for (NSUInteger i=0;i<10;i++) c.to[i]=SinnerButtonBit([p[SinnerAssignmentKey(i)] unsignedIntegerValue]);
    int percent=[p[@"padDeadZone"] intValue];
    c.deadZone=percent==12?4000:32768*percent/100; // preserve the original SDL cutoff
    c.trigger=32768*[p[@"padTrigger"] intValue]/100;
    c.response=[p[@"padResponse"] unsignedCharValue];
    c.repeat=[p[@"padRepeat"] unsignedCharValue];
    c.vibration=[p[@"padVibration"] unsignedCharValue];
    c.prompts=[p[@"padPrompts"] unsignedCharValue];
    c.invertLeftY=[p[@"padInvertLeftY"] boolValue];
    c.invertRightY=[p[@"padInvertRightY"] boolValue];
    c.swapSticks=[p[@"padSwapSticks"] boolValue];
    c.eastConfirm=[p[@"padMenuEast"] boolValue];
    c.pauseOnDisconnect=[p[@"padDisconnect"] boolValue];
    return c;
}
uint16_t SinnerGameButtons(const SinnerController *layout, uint16_t raw) {
    // Select belongs exclusively to Glass. Keep Start and the D-pad intact.
    uint16_t result=raw&0x00f8;
    for (NSUInteger i=0;i<10;i++) if (raw&SinnerButtonBit(i)) result|=layout->to[i];
    return result;
}
uint16_t SinnerMenuButtons(const SinnerController *layout, uint16_t raw) {
    uint16_t east=SinnerButtonBit(7),south=SinnerButtonBit(8);
    if (!layout->eastConfirm) return raw;
    return (raw&~(east|south)) | ((raw&east)?south:0) | ((raw&south)?east:0);
}
uint8_t SinnerAxis(const SinnerController *layout, int16_t value) {
    int v=value, magnitude=abs(v);
    if (magnitude<layout->deadZone) return 128;
    if (layout->response==1) magnitude=(magnitude+magnitude*magnitude/32768)/2;
    if (layout->response==2) magnitude=MIN(32768,magnitude*5/4);
    int scaled=32768+(v<0?-magnitude:magnitude);
    return (uint8_t)MIN(scaled>>8,255);
}
static uint8_t inverted(uint8_t v) { return v==128?128:255-v; }
void SinnerSticks(const SinnerController *layout, uint8_t axes[4]) {
    // PS2 order is right X, right Y, left X, left Y.
    if (layout->swapSticks) {
        uint8_t x=axes[0],y=axes[1];
        axes[0]=axes[2]; axes[1]=axes[3];
        axes[2]=x; axes[3]=y;
    }
    if (layout->invertRightY) axes[1]=inverted(axes[1]);
    if (layout->invertLeftY) axes[3]=inverted(axes[3]);
}

// SDL2 GameControllerType values. The active SDL handle is the authority,
// including when the system has more than one controller paired.
SinnerPromptFamily SinnerKnownFamily(int type, NSString *name) {
    switch (type) {
        case 5: case 11: case 12: case 13: return SinnerSwitch; // Pro / Joy-Con
        case 1: case 2: return SinnerXbox;
        case 3: case 4: case 7: return SinnerPlayStation;
    }
    NSString *n=name.lowercaseString;
    if ([n containsString:@"nintendo"] || [n containsString:@"joy-con"] ||
        [n containsString:@"switch pro"] || [n containsString:@"switch 2"]) return SinnerSwitch;
    if ([n containsString:@"xbox"]) return SinnerXbox;
    if ([n containsString:@"dualsense"] || [n containsString:@"dualshock"] ||
        [n containsString:@"playstation"]) return SinnerPlayStation;
    return SinnerAutomatic;
}
SinnerPromptFamily SinnerDetectPad(int type, NSString *name, NSString *bottomSymbol) {
    SinnerPromptFamily known=SinnerKnownFamily(type,name);
    if (known!=SinnerAutomatic) return known;
    if (type==8 || type==9 || type==10) return SinnerXbox; // ABXY
    if ([bottomSymbol hasPrefix:@"b."]) return SinnerSwitch;
    if ([bottomSymbol hasPrefix:@"a."]) return SinnerXbox;
    return SinnerPlayStation;
}
SinnerController SinnerResolveLayout(SinnerController settings, BOOL connected, SinnerPromptFamily detected) {
    if (!connected) {
        // Touch and keyboard go straight to PS2 actions without remapping.
        settings.prompts=SinnerPlayStation;
        for (NSUInteger i=0;i<10;i++) settings.to[i]=SinnerButtonBit(i);
    } else if (settings.prompts==SinnerAutomatic) {
        settings.prompts=detected;
    }
    return settings;
}
NSUInteger SinnerSourceButton(SinnerController layout, NSUInteger gameButton) {
    uint16_t wanted=SinnerButtonBit(gameButton);
    for (NSUInteger i=0;i<10;i++) if (layout.to[i]==wanted) return i;
    return gameButton;
}
// Low nibble identifies the family. The next ten nibbles give the physical
// position for each game action, in SinnerButtonNames order. Zero means
// leave the game renderer alone. Menu confirmation never changes this key.
uint64_t SinnerPromptKey(SinnerController layout) {
    if (layout.prompts>=SinnerAutomatic) return 0;
    uint64_t key=layout.prompts+1;
    for (NSUInteger i=0;i<10;i++) key|=(uint64_t)SinnerSourceButton(layout,i)<<(4+i*4);
    return key;
}

// Preserve existing 0.0.9 shared defaults and named layouts. Store separate
// copies only for recognized families the player explicitly enabled.
static NSString *familyKey(SinnerPromptFamily family) {
    return [NSString stringWithFormat:@"SinnerPadFamily1-%u",family];
}
@implementation SinnerLayoutDraft {
    NSUserDefaults *_defaults;
    NSDictionary *_initial;
    NSMutableDictionary *_layouts;
    BOOL _editing;
}
- (instancetype)initWithDefaults:(NSUserDefaults *)defaults {
    if (!(self=[super init])) return nil;
    _defaults=defaults;
    _layouts=[NSMutableDictionary dictionary];
    _family=SinnerAutomatic;
    NSMutableDictionary *shared=[NSMutableDictionary dictionary];
    for (NSString *key in SinnerControllerDefaults()) shared[key]=[defaults objectForKey:key];
    _layouts[@(SinnerAutomatic)]=SinnerControllerPreferences(shared);
    for (SinnerPromptFamily f=SinnerPlayStation;f<SinnerAutomatic;f++) {
        NSDictionary *record=[defaults dictionaryForKey:familyKey(f)];
        NSDictionary *layout=SinnerLayoutSnapshot(record[@"layout"]);
        if (layout && [@[@YES,@NO] containsObject:record[@"enabled"]])
            _layouts[@(f)]=@{@"enabled":record[@"enabled"],@"layout":layout};
    }
    _initial=_layouts.copy;
    return self;
}
- (NSDictionary *)layoutForFamily:(SinnerPromptFamily)family {
    if (family<SinnerAutomatic && [_layouts[@(family)][@"enabled"] boolValue])
        return _layouts[@(family)][@"layout"];
    return _layouts[@(SinnerAutomatic)];
}
- (BOOL)separate {
    return _family<SinnerAutomatic && [_layouts[@(_family)][@"enabled"] boolValue];
}
- (void)stash:(NSDictionary *)values {
    if (!_editing) return;
    NSDictionary *settings=SinnerLayoutSnapshot(values);
    if (!settings) return;
    if (self.separate) _layouts[@(_family)]=@{@"enabled":@YES,@"layout":settings};
    else _layouts[@(SinnerAutomatic)]=settings;
}
- (void)activate:(SinnerPromptFamily)family values:(NSMutableDictionary *)values {
    [self stash:values];
    _family=family<SinnerAutomatic?family:SinnerAutomatic;
    [values addEntriesFromDictionary:[self layoutForFamily:_family]];
    _editing=YES;
}
- (void)setSeparate:(BOOL)enabled values:(NSMutableDictionary *)values {
    if (!_editing || _family>=SinnerAutomatic || enabled==self.separate) return;
    [self stash:values];
    NSDictionary *settings=_layouts[@(_family)][@"layout"]?:_layouts[@(SinnerAutomatic)];
    if (!enabled && !_initial[@(_family)] && [settings isEqual:_layouts[@(SinnerAutomatic)]])
        [_layouts removeObjectForKey:@(_family)];
    else _layouts[@(_family)]=@{@"enabled":@(enabled),@"layout":settings};
    [values addEntriesFromDictionary:[self layoutForFamily:_family]];
}
- (BOOL)hasChanges:(NSDictionary *)values {
    [self stash:values];
    return ![_layouts isEqualToDictionary:_initial];
}
- (void)revert:(NSMutableDictionary *)values {
    _layouts=_initial.mutableCopy;
    [values addEntriesFromDictionary:[self layoutForFamily:_family]];
}
static NSArray *familyNames(void) {
    return @[@"playstation",@"switch",@"xbox"];
}

- (NSDictionary *)portableLayouts:(NSDictionary *)values {
    [self stash:values];
    NSMutableDictionary *out=[@{@"shared":_layouts[@(SinnerAutomatic)]} mutableCopy];
    for (SinnerPromptFamily f=SinnerPlayStation; f<SinnerAutomatic; f++) {
        NSDictionary *record=_layouts[@(f)];
        if (record) out[familyNames()[f]]=record;
    }
    return out.copy;
}

- (BOOL)stageLayouts:(NSDictionary *)layouts values:(NSMutableDictionary *)values {
    if (![layouts isKindOfClass:NSDictionary.class]) return NO;
    NSDictionary *shared=SinnerLayoutSnapshot(layouts[@"shared"]);
    if (!shared || ![shared isEqual:layouts[@"shared"]]) return NO;
    NSMutableDictionary *staged=[@{@(SinnerAutomatic):shared} mutableCopy];
    for (SinnerPromptFamily f=SinnerPlayStation; f<SinnerAutomatic; f++) {
        NSDictionary *record=layouts[familyNames()[f]];
        if (!record) continue;
        if (![record isKindOfClass:NSDictionary.class] || record.count!=2 ||
            ![@[@0,@1] containsObject:record[@"enabled"]]) return NO;
        NSDictionary *clean=SinnerLayoutSnapshot(record[@"layout"]);
        if (!clean || ![clean isEqual:record[@"layout"]]) return NO;
        staged[@(f)]=@{@"layout":clean, @"enabled":@([record[@"enabled"] boolValue])};
    }
    if (layouts.count!=staged.count) return NO;
    _layouts=staged;
    [values addEntriesFromDictionary:[self layoutForFamily:_family]];
    return YES;
}

- (void)apply:(NSDictionary *)values {
    [self stash:values];
    // A confirmed import replaces the draft as a set. Clear old per-family
    // overrides only when Play or Resume actually commits this draft.
    for (NSNumber *f in _initial) {
        if (!_layouts[f] && f.unsignedCharValue<SinnerAutomatic)
            [_defaults removeObjectForKey:familyKey(f.unsignedCharValue)];
    }
    for (NSNumber *f in _layouts) {
        NSDictionary *current=_layouts[f], *original=_initial[f];
        if ([current isEqual:original]) continue;
        if (f.unsignedCharValue==SinnerAutomatic) {
            // Persist the validated permutation together, including repairs
            // to invalid legacy entries which normalized to a default value.
            for (NSString *key in current) [_defaults setObject:current[key] forKey:key];
        } else [_defaults setObject:current forKey:familyKey(f.unsignedCharValue)];
    }
    _initial=_layouts.copy;
}
@end
