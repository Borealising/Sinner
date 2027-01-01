#import "SettingsFile.h"
#import "ControllerLayout.h"
#import "GraphicsProfiles.h"

static NSData *json(id document) {
    return [NSJSONSerialization dataWithJSONObject:document options:0 error:NULL];
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        assert(argc==2);
        NSString *suite=NSUUID.UUID.UUIDString;
        NSUserDefaults *defaults=[[NSUserDefaults alloc] initWithSuiteName:suite];
        SinnerLayoutDraft *pad=[[SinnerLayoutDraft alloc] initWithDefaults:defaults];
        NSArray *keys=@[@[@"mod_buttons"],@[@"shortcut_quick_save"],@[@"shortcut_quick_load"]];
        NSMutableDictionary *v=[SinnerPresets(120)[2][@"values"] mutableCopy];
        [v addEntriesFromDictionary:SinnerFraming()[2][@"values"]];
        [v addEntriesFromDictionary:@{
            @"menu_hint":@1,@"font_subtitles":@1,@"font_icons":@0,@"font_menus":@1,@"japanese_voices":@1,
            @"mod_sensor":@1,@"mod_ap_all":@0,@"mod_skip":@0,@"mod_speed_music":@1,@"mod_speed_cut":@0,
            @"cheat_al_bhed":@0,@"hideButtons":@0,@"showSticks":@1,@"hapticTouch":@1,@"hideGamepad":@1,
            @"hideKeyboard":@1,@"nativeText":@0,@"extraAudioBuffer":@0,@"fps_counter":@1,
            @"font":@9,@"language":@3,@"padOpacity":@55,@"volume":@45,@"music":@100,@"effects":@60,@"voices":@92,
            @"mod_encounters":@100,@"mod_speed":@300,@"mod_damage":@100,@"mod_defense":@150,@"mod_ap":@150,@"mod_enemies":@50,
            @"mod_buttons":@0x8200,@"shortcut_quick_save":@2,@"shortcut_quick_load":@4,
            @"displayFilter":@5,@"resolution":@2048,@"fsr":@0,@"hd_textures":@0,
            @"autoCardBackup":@1,@"checkSinnerReleases":@1,@"check_updates":@1,@"sinnerPlaySeconds":@504,
            @"card":@"private-metadata",@"localPath":@"private-metadata",@"name":@"private-metadata",@"device":@"private-metadata"
        }];
        [pad activate:SinnerSwitch values:v];
        [pad setSeparate:YES values:v];
        v[@"padDeadZone"]=@25;
        assert(SinnerAssign(v,SinnerAssignmentKey(1),@4));
        [pad activate:SinnerXbox values:v];
        [pad setSeparate:YES values:v];
        v[@"padDeadZone"]=@18;
        [pad activate:SinnerSwitch values:v];
        NSData *data=SinnerEncodeSettings(v,pad,keys);
        assert(data.length && data.length<65536);
        NSString *raw=[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        for (NSString *key in @[@"private-metadata",@"check_updates",@"autoCardBackup",@"sinnerPlaySeconds",@"checkSinnerReleases"])
            assert(![raw containsString:key]);
        NSURL *root=[NSURL fileURLWithPath:@(argv[1]) isDirectory:YES];
        NSURL *url=[root URLByAppendingPathComponent:@"settings.json"];
        assert([data writeToURL:url atomically:YES]);
        assert([SinnerReadSettingsFile(url) isEqual:data]);
        NSURL *link=[root URLByAppendingPathComponent:@"linked.json"];
        assert([NSFileManager.defaultManager createSymbolicLinkAtURL:link withDestinationURL:url error:NULL]);
        assert(!SinnerReadSettingsFile(link) && !SinnerReadSettingsFile(root));
        assert([[NSMutableData dataWithLength:65537] writeToURL:url atomically:YES]);
        assert(!SinnerReadSettingsFile(url));
        assert(!SinnerDecodeSettings([NSData data],keys));
        assert(!SinnerDecodeSettings([@"{" dataUsingEncoding:NSUTF8StringEncoding],keys));
        assert(!SinnerDecodeSettings([NSMutableData dataWithLength:65537],keys));
        NSDictionary *doc=SinnerDecodeSettings(data,keys);
        assert(doc && [doc[@"controllers"] count]==3);
        SinnerLayoutDraft *copy=[[SinnerLayoutDraft alloc] initWithDefaults:defaults];
        NSMutableDictionary *draft=[@{@"autoCardBackup":@0,@"checkSinnerReleases":@0,@"sinnerPlaySeconds":@123} mutableCopy];
        [copy activate:SinnerSwitch values:draft];
        assert(!copy.separate);
        assert(SinnerStageSettings(doc,draft,copy,keys,YES,YES,YES,(2<<8)|(1<<3)));
        assert(copy.separate && [draft[@"padDeadZone"] isEqual:@25]);
        assert([[copy layoutForFamily:SinnerXbox][@"padDeadZone"] isEqual:@18]);
        assert([draft[@"autoCardBackup"] isEqual:@0] && [draft[@"checkSinnerReleases"] isEqual:@0]);
        assert([draft[@"sinnerPlaySeconds"] isEqual:@123]);
        assert([SinnerEncodeSettings(draft,copy,keys) isEqual:data]);
        assert(![[[SinnerLayoutDraft alloc] initWithDefaults:defaults] hasChanges:@{}]);
        [copy revert:draft];
        assert(!copy.separate);
        assert(SinnerStageSettings(doc,draft,copy,keys,NO,NO,NO,2<<8));
        for (NSString *key in @[@"font",@"displayFilter",@"japanese_voices",@"language"]) assert([draft[key] isEqual:@0]);
        [copy apply:draft];
        SinnerLayoutDraft *saved=[[SinnerLayoutDraft alloc] initWithDefaults:defaults];
        [saved activate:SinnerSwitch values:draft];
        assert(saved.separate && [draft[@"padDeadZone"] isEqual:@25]);
        NSDictionary *before=draft.copy, *beforePads=[saved portableLayouts:draft];
        for (NSDictionary *edit in @[@{@"volume":@200},@{@"volume":@-1},@{@"mod_ap":@500.5},
                    @{@"name":@"bad"},@{@"checkSinnerReleases":@1},@{@"resolution":@99999},
                    @{@"shortcut_quick_load":@2},@{@"shortcut_quick_load":@3},@{@"shortcut_quick_load":@0x8202},
                    @{@"mod_buttons":@0},@{@"shortcut_quick_save":@65536},@{@"shortcut_fake":@1},
                    @{@"padOpacity":@10},@{@"font":@10},@{@"language":NSNull.null}]) {
            NSMutableDictionary *bad=doc.mutableCopy, *badValues=[doc[@"values"] mutableCopy];
            [badValues addEntriesFromDictionary:edit];
            bad[@"values"]=badValues;
            assert(!SinnerDecodeSettings(json(bad),keys));
            assert(!SinnerStageSettings(bad,draft,saved,keys,YES,YES,YES,2<<8));
            assert([before isEqual:draft] && [beforePads isEqual:[saved portableLayouts:draft]]);
        }
        for (NSDictionary *edit in @[@{@"format":@"Other"},@{@"version":@2},@{@"values":@[]},
                    @{@"extra":@1},@{@"controllers":@{@"shared":@{}}},@{@"controllers":NSNull.null},
                    @{@"controllers":@{@"shared":SinnerControllerDefaults(),@"switch":@{@"enabled":@1,@"layout":@{}}}}]) {
            NSMutableDictionary *bad=doc.mutableCopy;
            [bad addEntriesFromDictionary:edit];
            assert(!SinnerDecodeSettings(json(bad),keys));
            assert(!SinnerStageSettings(bad,draft,saved,keys,YES,YES,YES,2<<8));
            assert([before isEqual:draft] && [beforePads isEqual:[saved portableLayouts:draft]]);
        }
        [defaults removePersistentDomainForName:suite];
        puts("Settings tests passed for private fields, round trip, controller families, fallbacks, revert and invalid files.");
    }
}
