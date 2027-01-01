#import "GlassPage.h"
#import "ButtonPrompts.h"

static NSString *pressed(uint16_t buttons, uint8_t prompts) {
    NSMutableArray *names=[NSMutableArray array];
    if (buttons & PadSelect) [names addObject:@(SinnerPauseButton(prompts))];
    if (buttons & PadStart) [names addObject:@(SinnerStartButton(prompts))];
    if (buttons & PadUp) [names addObject:@"Up"];
    if (buttons & PadDown) [names addObject:@"Down"];
    if (buttons & PadLeft) [names addObject:@"Left"];
    if (buttons & PadRight) [names addObject:@"Right"];
    for (NSUInteger i=0;i<10;i++) if (buttons&SinnerButtonBit(i)) [names addObject:SinnerPhysicalNames(prompts)[i]];
    return names.count?[names componentsJoinedByString:@" + "]:@"—";
}

@interface SinnerMeter ()
- (instancetype)initWithPage:(FaythOptions *)page;
@end

@implementation SinnerMeter {
    UILabel *_raw,*_output,*_sticks,*_triggers;
    UIProgressView *_bars[4];
    SinnerController _layout;
    CFTimeInterval _last;
    uint16_t _lastRaw;
    BOOL _connected;
}
static UILabel *readout(UIStackView *s, NSString *key) {
    UILabel *v=[UILabel new];
    v.accessibilityIdentifier=key;
    v.font=[[UIFontMetrics defaultMetrics] scaledFontForFont:[UIFont monospacedDigitSystemFontOfSize:16 weight:UIFontWeightMedium]];
    v.adjustsFontForContentSizeCategory=YES;
    v.numberOfLines=0;
    v.text=@"—";
    [s addArrangedSubview:v];
    return v;
}
- (instancetype)initWithPage:(FaythOptions *)page {
    if (!(self=[super init])) return nil;
    _layout=SinnerEditorLayout(SinnerLayout(page.values));
    UIStackView *s=[page card:@"Controller input"];
    [page note:[NSString stringWithFormat:@"Test your draft without sending input to the game. Press %@ or tap Done to leave.",@(SinnerPauseButton(_layout.prompts))] in:s];
    _raw=readout(s,@"physicalInput");
    _raw.text=@"Waiting for a controller…";
    _output=readout(s,@"gameInput");
    _triggers=readout(s,@"triggerInput");
    s=[page card:@"Stick output"];
    _sticks=readout(s,@"stickInput");
    NSArray *labels=@[@"Left X",@"Left Y",@"Right X",@"Right Y"];
    for (int i=0;i<4;i++) {
        UIProgressView *bar=[[UIProgressView alloc] initWithProgressViewStyle:UIProgressViewStyleDefault];
        bar.progress=.5; bar.accessibilityLabel=labels[i];
        _bars[i]=bar;
        [page row:labels[i] control:bar in:s];
        // Activate only once the bar is inside its row. An accessibility
        // row stacks vertically and already stretches to the card width.
        if (!UIContentSizeCategoryIsAccessibilityCategory(page.traitCollection.preferredContentSizeCategory))
            [bar.widthAnchor constraintEqualToAnchor:s.widthAnchor multiplier:.55].active=YES;
    }
    [page note:@"Center is 128. The bars show the dead zone, response and stick directions you selected." in:s];
    page.legend.text=[@(SinnerPauseButton(_layout.prompts)) stringByAppendingString:@" to finish testing"];
    page.legend.accessibilityLabel=page.legend.text;
    return self;
}
- (void)sample:(uint16_t)raw axes:(const int16_t *)a {
    if (!a) {
        if (_connected) {
            _raw.text=@"Disconnected. Reconnect a controller to continue.";
            _output.text=_sticks.text=_triggers.text=@"—";
            for (int i=0;i<4;i++) _bars[i].progress=.5;
            _connected=NO;
        }
        return;
    }
    CFTimeInterval now=CACurrentMediaTime();
    if (_connected && raw==_lastRaw && now-_last<1./20.) return;
    _connected=YES; _last=now; _lastRaw=raw;
    // SDL reports left stick, right stick, left and right analog triggers.
    uint8_t axes[4]={SinnerAxis(&_layout,a[2]),SinnerAxis(&_layout,a[3]),
                     SinnerAxis(&_layout,a[0]),SinnerAxis(&_layout,a[1])};
    SinnerSticks(&_layout,axes);
    uint16_t digitized=raw&~(SinnerButtonBit(2)|SinnerButtonBit(3));
    if (a[4]>_layout.trigger) digitized|=SinnerButtonBit(2);
    if (a[5]>_layout.trigger) digitized|=SinnerButtonBit(3);
    _raw.text=[@"Controller  ·  " stringByAppendingString:pressed(raw,_layout.prompts)];
    _output.text=[@"Game  ·  " stringByAppendingString:pressed(SinnerGameButtons(&_layout,digitized),0)];
    NSArray *names=SinnerPhysicalNames(_layout.prompts);
    _triggers.text=[NSString stringWithFormat:@"%@   %3d%%          %@   %3d%%",names[2],MAX(0,a[4])*100/32767,names[3],MAX(0,a[5])*100/32767];
    _sticks.text=[NSString stringWithFormat:@"L   %3u, %3u       R   %3u, %3u",axes[2],axes[3],axes[0],axes[1]];
    for (int i=0;i<4;i++) _bars[i].progress=axes[(i+2)%4]/255.f;
}
@end

@implementation FaythOptions (ControllerPanels)
- (void)inputTest {
    [self showPanel:@"Test Controller" content:^(FaythOptions *page){
        page.controllerPage=YES;
        page.meter=[[SinnerMeter alloc] initWithPage:page];
    }];
}
- (void)resetAssignments {
    for (NSUInteger i=0;i<10;i++) self.values[SinnerAssignmentKey(i)]=@(i);
}
- (void)renderAssignments {
    self.controllerPage=YES;
    __weak typeof(self) owner=self;
    UIStackView *s=[self card:@"Gameplay buttons"];
    [self note:@"Pick an output for each physical button. Assigning one that is already taken swaps the two. Shortcuts use the new outputs. Select, Start, D-pad, touch and keyboard stay unchanged." in:s];
    NSArray *sides=@[@"Bottom",@"Right",@"Left",@"Top"];
    NSArray *physical=SinnerPhysicalNames(SinnerEditorLayout(SinnerLayout(self.values)).prompts);
    NSArray *source=@[@8,@7,@9,@6,@4,@5,@2,@3,@0,@1];
    NSArray *names=SinnerButtonNames();
    NSMutableArray *choices=[NSMutableArray array];
    for (NSNumber *i in source) [choices addObject:names[i.unsignedIntegerValue]];
    for (NSUInteger i=0;i<source.count;i++) {
        NSString *key=SinnerAssignmentKey([source[i] unsignedIntegerValue]);
        NSString *label=physical[[source[i] unsignedIntegerValue]];
        if (i<sides.count) label=[NSString stringWithFormat:@"%@ · %@",sides[i],label];
        [self menu:key title:label values:source labels:choices in:s];
    }
    [s addArrangedSubview:SinnerAction(@"Test Controller",@"gamecontroller",@"testController",NO,^{ [owner inputTest]; })];
    [s addArrangedSubview:SinnerAction(@"Swap Bottom / Right and Left / Top",@"arrow.left.arrow.right",@"swapFaces",NO,^{
        // Swap the current face assignments even if they route to shoulders.
        SinnerAssign(owner.values,SinnerAssignmentKey(8),owner.values[SinnerAssignmentKey(7)]);
        SinnerAssign(owner.values,SinnerAssignmentKey(9),owner.values[SinnerAssignmentKey(6)]);
        [owner render];
    })];
    [s addArrangedSubview:SinnerAction(@"Reset Button Assignments",@"arrow.uturn.backward",@"resetButtons",NO,^{
        [owner resetAssignments]; [owner render];
    })];
}
- (void)renderController {
    self.controllerPage=YES;
    __weak typeof(self) owner=self;
    SinnerPromptFamily family=self.layouts.family;
    NSString *familyName=SinnerPromptStyleName(family);
    BOOL separate=self.layouts.separate;
    NSString *heading=separate?[familyName stringByAppendingString:@" layout"]:@"Shared layout";
    UIStackView *s=[self card:heading];
    if (family!=SinnerAutomatic) {
        UISwitch *toggle=[UISwitch new];
        toggle.on=separate;
        toggle.accessibilityIdentifier=@"separateLayout";
        toggle.accessibilityLabel=[NSString stringWithFormat:@"Separate %@ layout",familyName];
        [toggle addAction:[UIAction actionWithHandler:^(UIAction *action){
            if (owner.layouts.family!=family) return;
            [owner.layouts setSeparate:[(UISwitch *)action.sender isOn] values:owner.values];
            [owner render];
        }] forControlEvents:UIControlEventValueChanged];
        [self row:toggle.accessibilityLabel control:toggle in:s];
        [self note:separate?[NSString stringWithFormat:@"These settings follow %@ controllers automatically. Turn this off to use the shared layout and keep your separate one for later.",familyName]:
            @"Changes here apply to every controller using the shared layout. Enable a separate layout to personalize this family. Play or Resume saves your changes." in:s];
    } else {
        [self note:@"Connect a recognized Switch, Xbox or PlayStation controller to keep separate settings for that family. Other controllers use this shared layout." in:s];
    }
    [s addArrangedSubview:SinnerAction(@"Test Controller",@"gamecontroller",@"testController",YES,^{ [owner inputTest]; })];
    [s addArrangedSubview:SinnerAction(@"Remap Gameplay Buttons",@"arrow.left.arrow.right",@"remapButtons",NO,^{
        [owner showPanel:@"Remap Buttons" content:^(FaythOptions *page){ [page renderAssignments]; }];
    })];
    [self menu:@"padPrompts" title:@"Button prompts" values:@[@3,@0,@1,@2] labels:@[@"Automatic",@"PlayStation",@"Switch",@"Xbox"] in:s];
    SinnerController current=SinnerEditorLayout(SinnerLayout(self.values));
    NSString *preview=[NSString stringWithFormat:@"Controller preview · %@\nCross → %@    Circle → %@    Triangle → %@    Square → %@",
        SinnerPromptStyleName(current.prompts),SinnerPhysicalNames(current.prompts)[SinnerSourceButton(current,8)],
        SinnerPhysicalNames(current.prompts)[SinnerSourceButton(current,7)],SinnerPhysicalNames(current.prompts)[SinnerSourceButton(current,6)],
        SinnerPhysicalNames(current.prompts)[SinnerSourceButton(current,9)]];
    [self note:preview in:s];
    [self note:@"Automatic follows the active controller. In-game icons follow your remaps. Touch or disconnect to return to PS2 prompts. Choose a family here if your gamepad is identified incorrectly." in:s];
    [self toggle:@"padDisconnect" title:@"Pause on disconnect" in:s];
    [self toggle:@"hideGamepad" title:@"Hide touch with gamepad" in:s];
    [self note:[NSString stringWithFormat:@"%@ opens Glass. %@ stays in the game. If the controller disconnects, touch buttons return unless you hid them separately.",
        @(SinnerPauseButton(current.prompts)),@(SinnerStartButton(current.prompts))] in:s];

    s=[self card:@"My layouts"];
    [self note:@"Save up to three gamepad setups on this iPad. Layouts include vibration and Glass navigation. Shortcuts and touch controls stay separate. Saving and clearing take effect immediately." in:s];
    [self addProfiles:YES to:s];

    s=[self card:@"Sticks & triggers"];
    [self menu:@"padDeadZone" title:@"Stick dead zone" values:@[@0,@5,@12,@18,@25,@35]
         labels:@[@"Off",@"5%",@"12% · Default",@"18%",@"25%",@"35%"] in:s];
    [self menu:@"padResponse" title:@"Stick response" values:@[@0,@1,@2] labels:@[@"Standard",@"Precision",@"Quick"] in:s];
    [self menu:@"padTrigger" title:@"Trigger threshold" values:@[@10,@25,@50,@75]
         labels:@[@"10%",@"25% · Default",@"50%",@"75%"] in:s];
    [self toggle:@"padSwapSticks" title:@"Swap sticks" in:s];
    [self toggle:@"padInvertLeftY" title:@"Invert left Y" in:s];
    [self toggle:@"padInvertRightY" title:@"Invert right Y" in:s];
    [self note:@"A larger dead zone helps with drift. Precision slows small movements. Quick reaches full tilt earlier. Inversion applies after swapping." in:s];

    s=[self card:@"Controller vibration"];
    [self menu:@"padVibration" title:@"Strength" values:@[@0,@25,@50,@75,@100]
         labels:@[@"Off",@"25%",@"50%",@"75%",@"100%"] in:s];
    [self note:@"Enable vibration in the game’s Config menu too. Test sends a short pulse at the selected strength. Touch feedback is separate." in:s];
    UIButton *pulse=SinnerAction(@"Test Vibration",@"waveform",@"testVibration",NO,^{
        owner.pendingVibration=owner.values[@"padVibration"].unsignedCharValue;
    });
    pulse.enabled=self.values[@"padVibration"].intValue>0;
    [s addArrangedSubview:pulse];
    self.vibrationStatus=readout(s,@"vibrationStatus");
    self.vibrationStatus.text=pulse.enabled?@"Ready to test.":@"Select a strength to test.";

    s=[self card:@"Glass navigation"];
    NSArray *buttons=SinnerPhysicalNames(SinnerEditorLayout(SinnerLayout(self.values)).prompts);
    [self menu:@"padMenuEast" title:@"Confirm button" values:@[@0,@1]
         labels:@[[@"Bottom · " stringByAppendingString:buttons[8]],[@"Right · " stringByAppendingString:buttons[7]]] in:s];
    [self menu:@"padRepeat" title:@"Direction repeat" values:@[@0,@1,@2,@3] labels:@[@"Standard",@"Slow",@"Fast",@"Off"] in:s];
    [self note:@"The other face button goes back. These changes apply the next time you open Glass. Only direction inputs repeat." in:s];
    [s addArrangedSubview:SinnerAction(@"Reset Controller Settings",@"arrow.uturn.backward",@"resetController",NO,^{
        [owner confirm:[NSString stringWithFormat:@"Reset %@?",heading] message:@"Reset the buttons, sticks, triggers, vibration, disconnect behavior and Glass navigation for this layout. Other layouts, shortcuts and touch settings stay unchanged."
             action:@"Reset Controller" perform:^{
                 if (owner.layouts.family!=family || owner.layouts.separate!=separate) {
                     [owner.navigationController popToViewController:owner animated:NO];
                     [owner notice:@"Controller changed" message:@"Reopen the reset prompt to reset the active layout."];
                     return;
                 }
                 [owner.values addEntriesFromDictionary:SinnerControllerDefaults()];
                 [owner.navigationController popToViewController:owner animated:NO];
                 [owner render];
             }];
    })];
}
- (void)openController {
    [self showPanel:@"Controller Settings" content:^(FaythOptions *page){ [page renderController]; }];
}
@end
