#import "GlassPage.h"
#import "GraphicsProfiles.h"

extern bool of_spatial_available(void);

static void describe(UIButton *action, NSString *text) {
    UIButtonConfiguration *c=action.configuration;
    c.subtitle=text;
    c.titleAlignment=UIButtonConfigurationTitleAlignmentLeading;
    action.configuration=c;
}

@implementation FaythOptions (GraphicsPanels)
- (NSInteger)screenRate {
    UIWindowScene *scene=self.viewIfLoaded.window.windowScene?:self.navigationController.viewIfLoaded.window.windowScene;
    return scene.screen.maximumFramesPerSecond?:60;
}
- (BOOL)applyDisplay:(NSDictionary *)settings {
    if (!SinnerApplyGraphics(self.values,settings,of_spatial_available())) {
        [self notice:@"Profile unavailable" message:@"Review the current graphics settings and save the profile again."];
        return NO;
    }
    for (FaythOptions *page in self.navigationController.viewControllers) {
        NSInteger rows=self.values[@"resolution"].integerValue;
        if (!page.page && rows!=416 && rows!=832) page.lastHeight=self.values[@"resolution"];
    }
    [self render];
    return YES;
}
- (void)renderGraphicsPresets {
    __weak typeof(self) owner=self;
    NSInteger hz=[self screenRate];
    NSString *active=SinnerGraphicsLabel(self.values,hz);
    UIStackView *s=[self card:[NSString stringWithFormat:@"Current · %@",active]];
    [self note:[NSString stringWithFormat:@"%@  ·  %@",SinnerGraphicsSummary(self.values),SinnerFramingLabel(self.values)] in:s];
    [self note:@"Choose a preset, then Play or Resume. Targets depend on the scene and device. Presets leave your framing, text, audio, controls and game speed alone." in:s];
    for (NSDictionary *preset in SinnerPresets(hz)) {
        BOOL chosen=[active isEqual:preset[@"title"]];
        UIButton *entry=SinnerAction(preset[@"title"],chosen?@"checkmark.circle.fill":preset[@"symbol"],
            [@"preset-" stringByAppendingString:preset[@"id"]],chosen,^{ [owner applyDisplay:preset[@"values"]]; });
        entry.enabled=[preset[@"enabled"] boolValue];
        describe(entry,entry.enabled?SinnerGraphicsSummary(preset[@"values"]):@"Requires a 90 Hz or faster display");
        [s addArrangedSubview:entry];
    }
    [self note:@"Built-in presets use automatic VSync, bilinear scaling and standard display output. Adaptive uses FSR 1 with a 1080p ceiling. High Refresh targets up to 120 fps on supported displays." in:s];

    s=[self card:@"Framing"];
    [self note:@"Expanded views show more above and below in 3D. Some scripted shots can reveal gaps." in:s];
    for (NSDictionary *item in SinnerFraming()) {
        BOOL chosen=[SinnerFramingLabel(item[@"values"]) isEqual:SinnerFramingLabel(self.values)];
        [s addArrangedSubview:SinnerAction(item[@"title"],chosen?@"checkmark.circle.fill":@"aspectratio",nil,chosen,^{
            [owner applyDisplay:item[@"values"]];
        })];
    }
    s=[self card:@"My profiles"];
    [self note:@"Save up to three setups on this iPad, including framing, texture packs, lighting, filtering and Retina output. Saving or clearing a profile takes effect immediately." in:s];
    [self addProfiles:NO to:s];
    UIButton *undo=SinnerAction(@"Revert Graphics Edits",@"arrow.uturn.backward",@"undoGraphics",NO,^{
        [owner applyDisplay:SinnerGraphicsSnapshot(owner.initial)];
    });
    undo.enabled=![SinnerGraphicsSnapshot(self.values) isEqual:SinnerGraphicsSnapshot(self.initial)];
    [s addArrangedSubview:undo];
    [self note:@"Revert restores the graphics settings from when you opened Glass. It leaves your stored profiles and all other edits alone." in:s];
}
- (UIButton *)presetsButton {
    __weak typeof(self) owner=self;
    UIButton *entry=SinnerAction(@"Graphics Presets",@"slider.horizontal.3",@"graphicsPresets",NO,^{
        [owner showPanel:@"Graphics Presets" content:^(FaythOptions *page){ [page renderGraphicsPresets]; }];
    });
    describe(entry,[NSString stringWithFormat:@"%@  ·  %@",SinnerGraphicsLabel(self.values,[self screenRate]),SinnerGraphicsSummary(self.values)]);
    return entry;
}
@end
