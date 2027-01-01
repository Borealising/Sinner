#import "GlassPage.h"
#import "GraphicsProfiles.h"
#import "ButtonPrompts.h"

extern bool of_spatial_available(void);

// A slot stores only the settings understood by the appropriate model.
// Neither controller identifiers nor keyboard, touch or audio settings are saved.
static NSString *keyFor(NSInteger slot, BOOL pad) {
    return [NSString stringWithFormat:@"Sinner%@Profile1-%ld",pad?@"Controller":@"Graphics",(long)slot];
}
static NSString *titleFor(NSInteger slot, BOOL pad) {
    NSString *label=[NSUserDefaults.standardUserDefaults objectForKey:[keyFor(slot,pad) stringByAppendingString:@"-name"]];
    if ([label isKindOfClass:NSString.class] && label.length && label.length<=128) return label;
    return [NSString stringWithFormat:@"%@ %ld",pad?@"Layout":@"Profile",(long)slot];
}
static NSDictionary *snapshot(NSDictionary *values, BOOL pad) {
    return pad?SinnerLayoutSnapshot(values):SinnerGraphicsSnapshot(values);
}
static NSDictionary *readSlot(NSInteger slot, BOOL pad) {
    return snapshot([NSUserDefaults.standardUserDefaults dictionaryForKey:keyFor(slot,pad)],pad);
}
static NSString *summary(NSDictionary *settings, BOOL pad) {
    if (!settings) return @"Empty  ·  Save current settings";
    if (pad) {
        SinnerController c=SinnerLayout(settings);
        unsigned changed=0;
        for (NSUInteger i=0;i<10;i++) if (c.to[i]!=SinnerButtonBit(i)) changed++;
        NSString *style=SinnerPromptStyleName(c.prompts);
        c=SinnerEditorLayout(c);
        return [NSString stringWithFormat:@"%@ · %@%% dead zone · %u remapped · %@ confirms",
            style,settings[@"padDeadZone"],changed,SinnerPhysicalNames(c.prompts)[c.eastConfirm?7:8]];
    }
    return [NSString stringWithFormat:@"%@  ·  %@",SinnerGraphicsSummary(settings),SinnerFramingLabel(settings)];
}

@implementation FaythOptions (ProfilePanels)
- (void)leaveProfile {
    [self.navigationController popToViewController:self animated:NO];
    [self render];
}
- (void)renameProfile:(NSInteger)slot pad:(BOOL)pad {
    NSString *key=[keyFor(slot,pad) stringByAppendingString:@"-name"];
    UIAlertController *alert=[UIAlertController alertControllerWithTitle:pad?@"Name Layout":@"Name Profile"
        message:@"Up to 32 characters. Leave blank to use the original name." preferredStyle:UIAlertControllerStyleAlert];
    [alert addTextFieldWithConfigurationHandler:^(UITextField *field){
        field.text=titleFor(slot,pad); field.clearButtonMode=UITextFieldViewModeAlways;
    }];
    UITextField *field=alert.textFields.firstObject;
    [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [alert addAction:[UIAlertAction actionWithTitle:@"Save" style:UIAlertActionStyleDefault handler:^(UIAlertAction *a){
        NSString *name=[[field.text componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet] componentsJoinedByString:@" "];
        name=[name stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if (name.length>32) name=[name substringWithRange:[name rangeOfComposedCharacterSequencesForRange:NSMakeRange(0,32)]];
        if (name.length && name.length<=128) [NSUserDefaults.standardUserDefaults setObject:name forKey:key];
        else [NSUserDefaults.standardUserDefaults removeObjectForKey:key];
        [self leaveProfile];
    }]];
    [self.navigationController.topViewController presentViewController:alert animated:YES completion:nil];
}
- (void)showProfile:(NSInteger)slot controller:(BOOL)pad {
    __weak typeof(self) owner=self;
    NSString *key=keyFor(slot,pad), *title=titleFor(slot,pad);
    NSDictionary *saved=readSlot(slot,pad);
    [self showPanel:title content:^(FaythOptions *page){
        page.controllerPage=pad;
        UIStackView *s=[page card:title];
        if (saved) {
            [page note:summary(saved,pad) in:s];
            if (!pad && [saved[@"displayFilter"] intValue]==5 && !of_spatial_available())
                [page note:@"MetalFX is unavailable here. This profile will use bilinear scaling." in:s];
            [s addArrangedSubview:SinnerAction(pad?@"Apply Layout":@"Apply Profile",@"arrow.down.circle",@"applyProfile",YES,^{
                if (pad) [owner.values addEntriesFromDictionary:saved];
                else if (![owner applyDisplay:saved]) return;
                [owner leaveProfile];
            })];
            [s addArrangedSubview:SinnerAction(pad?@"Name Layout":@"Name Profile",@"pencil",@"renameProfile",NO,^{
                [owner renameProfile:slot pad:pad];
            })];
        }
        NSDictionary *draft=snapshot(page.values,pad);
        if (draft) [page note:[@"Current draft\n" stringByAppendingString:summary(draft,pad)] in:s];
        else [page note:@"Review the current settings before saving." in:s];
        void (^save)(void)=^{
            if (!draft) return;
            [NSUserDefaults.standardUserDefaults setObject:draft forKey:key];
            [owner leaveProfile];
        };
        UIButton *store=SinnerAction(saved?@"Replace with Current Settings":@"Save Current Settings",
            @"square.and.arrow.down",@"saveProfile",!saved,^{
                if (!saved) { save(); return; }
                [owner confirm:[NSString stringWithFormat:@"Replace %@?",title]
                    message:pad?@"Save the current controller settings in this slot.":@"Save the current graphics settings in this slot."
                    action:pad?@"Replace Layout":@"Replace Profile" perform:save];
        });
        store.enabled=draft!=nil;
        [s addArrangedSubview:store];
        if (saved) {
            UIButton *clear=SinnerAction(pad?@"Clear Layout":@"Clear Profile",@"trash",@"clearProfile",NO,^{
                [owner confirm:[NSString stringWithFormat:@"Clear %@?",title] message:@"Your current settings stay unchanged."
                    action:pad?@"Clear Layout":@"Clear Profile" perform:^{
                        [NSUserDefaults.standardUserDefaults removeObjectForKey:key];
                        [NSUserDefaults.standardUserDefaults removeObjectForKey:[key stringByAppendingString:@"-name"]];
                        [owner leaveProfile];
                    }];
            });
            clear.tintColor=UIColor.systemOrangeColor;
            [s addArrangedSubview:clear];
        }
    }];
}
- (void)addProfiles:(BOOL)pad to:(UIStackView *)s {
    __weak typeof(self) owner=self;
    for (NSInteger i=1;i<=3;i++) {
        NSDictionary *saved=readSlot(i,pad);
        UIButton *entry=SinnerAction(titleFor(i,pad),saved?@"bookmark.fill":@"bookmark",
            [NSString stringWithFormat:@"%@-%ld",pad?@"layout":@"profile",(long)i],NO,^{ [owner showProfile:i controller:pad]; });
        if (pad) {
            UIButtonConfiguration *c=entry.configuration;
            c.subtitle=summary(saved,YES);
            c.titleAlignment=UIButtonConfigurationTitleAlignmentLeading;
            entry.configuration=c;
        } else {
            NSString *detail=saved?[NSString stringWithFormat:@"%@  ·  %@",SinnerGraphicsTarget(saved),SinnerFramingLabel(saved)]:
                @"Empty  ·  Save current settings";
            SinnerDescribeGraphics(entry,detail);
        }
        [s addArrangedSubview:entry];
    }
}
@end
