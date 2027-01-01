#import "GraphicsProfiles.h"

int main(void) {
    @autoreleasepool {
        NSDictionary *original=@{}, *wide=@{@"widescreen":@1};
        assert(SinnerDisplayHeight(2048,2732,original)==2048);
        assert(SinnerDisplayHeight(2732,2048,wide)==1536);
        assert(SinnerDisplayHeight(2732,2048,@{@"widescreen":@1,@"wide_ten":@1})==1706);
        assert(SinnerDisplayHeight(2732,2048,@{@"widescreen":@1,@"expand_y":@1})==2048);
        assert(SinnerDisplayHeight(0,2048,original)==0);
        assert(SinnerDisplayHeight(1600,832,wide)==830);
        assert(!SinnerIsRenderHeight(@832) && !SinnerIsRenderHeight(@4322));
        assert(!SinnerIsRenderHeight(@1234.5) && !SinnerIsRenderHeight(@"1440"));
        assert(([SinnerRenderHeights(2048,@1536) isEqual:@[@480,@720,@1080,@1440,@1536,@2048,@2160,@4096]]));
        assert(([SinnerRenderHeights(1080,@1080) isEqual:@[@480,@720,@1080,@1440,@2160]]));
        assert([SinnerRenderHeights(3000,nil).lastObject isEqual:@4320]);
        assert([SinnerRenderLabel(@1536,1536) isEqual:@"1536p · Display"]);
        assert([SinnerRenderLabel(@4096,2048) isEqual:@"4096p · 2× display"]);
        NSDictionary *other=@{@"language":@2,@"font":@6,@"nativeText":@1,@"master":@42,
                              @"shortcut_quick_save":@9,@"mod_speed":@100,@"autoCardBackup":@1};
        NSMutableDictionary *v=[other mutableCopy];
        [v addEntriesFromDictionary:SinnerPresets(120).firstObject[@"values"]];
        NSArray *frames=[SinnerFraming() valueForKey:@"title"];
        NSArray *order=@[@"4:3 · Original",@"16:10 · Standard",@"16:10 · Expanded",@"16:9 · Standard",@"16:9 · Expanded"];
        assert([frames isEqual:order]);
        [v addEntriesFromDictionary:SinnerFraming()[[frames indexOfObject:@"16:10 · Expanded"]][@"values"]];
        v[@"hd_textures"]=@1;
        for (NSNumber *display in @[@60,@90,@120,@165]) {
            NSInteger hz=display.integerValue;
            NSArray *presets=SinnerPresets(hz);
            NSArray *titles=@[@"Battery Saver",@"Balanced",@"Adaptive",@"Quality",@"High Refresh"];
            assert([[presets valueForKey:@"title"] isEqual:titles]);
            assert([SinnerPresetSubtitle(presets[0]) isEqual:@"30 fps  ·  1×  ·  Standard models"]);
            assert([SinnerPresetSubtitle(presets[1]) isEqual:@"60 fps  ·  2×  ·  Detailed models"]);
            assert([SinnerPresetSubtitle(presets[2]) isEqual:@"60 fps  ·  Up to 1080p  ·  FSR 1"]);
            assert([SinnerPresetSubtitle(presets[3]) isEqual:@"60 fps  ·  1080p  ·  Realistic shadows"]);
            assert([SinnerPresetSubtitle(presets[4]) hasPrefix:hz>=120?@"120 fps":hz>=90?@"90 fps":@"90–120 fps"]);
            for (NSDictionary *preset in presets) {
                if (![preset[@"enabled"] boolValue]) { assert(hz<90 && [preset[@"id"] isEqual:@"fast"]); continue; }
                assert(SinnerApplyGraphics(v,preset[@"values"],YES));
                assert([SinnerGraphicsLabel(v,hz) isEqual:preset[@"title"]]);
                assert([v[@"frame_rate"] integerValue]<=hz && [v[@"frame_rate"] integerValue]<=120);
                assert([v[@"wide_ten"] boolValue] && [v[@"expand_y"] boolValue] && [v[@"camera"] isEqual:@1]);
                assert([v[@"hd_textures"] boolValue] && SinnerGraphicsSummary(v).length);
                for (NSString *key in other) assert([other[key] isEqual:v[key]]);
            }
        }
        NSDictionary *before=v.copy;
        for (NSDictionary *frame in SinnerFraming()) {
            assert(SinnerApplyGraphics(v,frame[@"values"],NO));
            assert([v[@"mod_detailed"] isEqual:before[@"mod_detailed"]]);
            assert([v[@"frame_rate"] isEqual:before[@"frame_rate"]]);
            assert([v[@"camera"] intValue]==(![v[@"widescreen"] boolValue]?0:([v[@"wide_ten"] boolValue]?1:2)));
        }
        assert(!SinnerApplyGraphics(v,@{@"displaySync":@3},YES));
        assert(SinnerApplyGraphics(v,@{@"displaySync":@2},YES));
        NSDictionary *saved=SinnerGraphicsSnapshot(v);
        assert([saved[@"displaySync"] isEqual:@2]);
        for (NSString *key in other) assert(!saved[key]);
        assert(!SinnerGraphicsSnapshot(@{@"resolution":@416}));
        assert(!SinnerApplyGraphics(v,@{@"resolution":@2160,@"mod_speed":@400},NO));
        assert(!SinnerApplyGraphics(v,@{@"resolution":@"416"},YES));
        assert(!SinnerApplyGraphics(v,@{@"frame_rate":@121},YES));
        assert(!SinnerApplyGraphics(v,@{@"displayFilter":@6},YES));
        assert([saved isEqual:SinnerGraphicsSnapshot(v)]);
        assert(SinnerApplyGraphics(v,@{@"resolution":@2048},YES));
        assert([SinnerGraphicsSnapshot(v)[@"resolution"] isEqual:@2048]);
        assert(SinnerApplyGraphics(v,@{@"resolution":@416,@"fsr":@1,@"autoScale":@1,@"displayFilter":@5},NO));
        assert(![v[@"fsr"] boolValue] && ![v[@"autoScale"] boolValue] && ![v[@"displayFilter"] boolValue]);
        assert(SinnerApplyGraphics(v,@{@"displayFilter":@5},YES) && [v[@"displayFilter"] isEqual:@5]);
        v[@"mod_speed"]=@200;
        assert(SinnerApplyGraphics(v,saved,YES) && [saved isEqual:SinnerGraphicsSnapshot(v)]);
        assert([v[@"mod_speed"] isEqual:@200]);
        puts("Graphics profile tests passed");
    }
    return 0;
}
