#import "GraphicsProfiles.h"

BOOL SinnerIsRenderHeight(id value) {
    if (![value isKindOfClass:NSNumber.class]) return NO;
    NSInteger rows=[value integerValue];
    return rows>=480 && rows<=4320 && !(rows%2) && rows!=832 && [value isEqualToNumber:@(rows)];
}

NSInteger SinnerDisplayHeight(NSInteger width, NSInteger height, NSDictionary *v) {
    // Use landscape pixels even when the screen reports portrait bounds.
    if (width<=0 || height<=0 || width>65536 || height>65536) return 0;
    BOOL wide=[v[@"widescreen"] boolValue] && ![v[@"expand_y"] boolValue];
    BOOL ten=[v[@"wide_ten"] boolValue];
    NSInteger w=MAX(width,height), h=MIN(width,height);
    NSInteger rows=MIN(h,wide ? (ten ? w*5/8 : w*9/16) : w*3/4);
    rows=MIN(rows,4320) & ~1L;
    if (rows==832) rows-=2;
    return SinnerIsRenderHeight(@(rows)) ? rows : 0;
}

NSArray<NSNumber *> *SinnerRenderHeights(NSInteger native, NSNumber *current) {
    NSMutableSet *heights=[NSMutableSet setWithArray:@[@480,@720,@1080,@1440,@2160]];
    if (SinnerIsRenderHeight(@(native))) {
        NSInteger top=MIN(4320,2*native);
        for (NSNumber *n in heights.allObjects) {
            if (n.integerValue>top || labs(n.integerValue-native)*50<=native) [heights removeObject:n];
        }
        [heights addObject:@(native)];
        [heights addObject:@(top)];
    }
    if (SinnerIsRenderHeight(current)) [heights addObject:current];
    return [heights.allObjects sortedArrayUsingSelector:@selector(compare:)];
}

NSString *SinnerRenderLabel(NSNumber *height, NSInteger native) {
    NSString *suffix=height.integerValue==native ? @" · Display" :
        height.integerValue==native*2 ? @" · 2× display" : @"";
    return [NSString stringWithFormat:@"%@p%@",height,suffix];
}

static NSDictionary *options(void) {
    static NSDictionary *values;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSArray *flag=@[@0,@1];
        values=@{
            @"resolution":@[@416,@832,@480,@720,@1080,@1440,@2160],
            @"frame_rate":@[@0,@30,@60,@90,@120,@144,@165,@1000],
            @"anisotropy":@[@1,@2,@4,@8,@16],
            @"displayFilter":@[@0,@1,@2,@3,@4,@5], @"displaySync":@[@0,@1,@2], @"shadow_strength":@[@0,@1,@2],
            @"widescreen":flag, @"wide_ten":flag, @"expand_y":flag, @"mod_detailed":flag,
            @"shadows":flag, @"shadows_on_characters":flag, @"shadows_by_characters":flag,
            @"shadows_by_scenery":flag, @"hd_textures":flag, @"antialias":flag,
            @"retinaOutput":flag, @"fsr":flag, @"autoScale":flag
        };
    });
    return values;
}
static NSDictionary *preset(NSString *name, NSString *icon, NSString *key, NSNumber *height,
                            NSNumber *fps, NSNumber *aniso, BOOL detailed, BOOL shadows, BOOL adaptive) {
    NSDictionary *tuning=@{
        @"resolution":height, @"frame_rate":fps, @"anisotropy":aniso,
        @"displayFilter":@0, @"displaySync":@0, @"retinaOutput":@0, @"antialias":@0,
        @"autoScale":@(adaptive), @"fsr":@(adaptive), @"mod_detailed":@(detailed),
        @"shadows":@(shadows), @"shadows_on_characters":@1, @"shadows_by_characters":@1,
        @"shadows_by_scenery":@1, @"shadow_strength":@1
    };
    return @{@"title":name, @"symbol":icon, @"id":key, @"values":tuning, @"enabled":@(fps.integerValue>0)};
}
NSArray<NSDictionary *> *SinnerPresets(NSInteger hz) {
    NSNumber *fast=hz>=120?@120:hz>=90?@90:@0;
    return @[
        preset(@"Battery Saver",@"leaf",@"battery",@416,@30,@1,NO,NO,NO),
        preset(@"Balanced",@"scale.3d",@"balanced",@832,@60,@4,YES,NO,NO),
        preset(@"Adaptive",@"gauge.with.dots.needle.50percent",@"adaptive",@1080,@60,@4,YES,NO,YES),
        preset(@"Quality",@"sparkles",@"detail",@1080,@60,@8,YES,YES,NO),
        preset(@"High Refresh",@"speedometer",@"fast",@832,fast,@2,YES,NO,NO)
    ];
}
NSArray<NSDictionary *> *SinnerFraming(void) {
    return @[
        @{@"title":@"4:3 · Original", @"values":@{@"widescreen":@0,@"wide_ten":@0,@"expand_y":@0}},
        @{@"title":@"16:10 · Standard", @"values":@{@"widescreen":@1,@"wide_ten":@1,@"expand_y":@0}},
        @{@"title":@"16:10 · Expanded", @"values":@{@"widescreen":@1,@"wide_ten":@1,@"expand_y":@1}},
        @{@"title":@"16:9 · Standard", @"values":@{@"widescreen":@1,@"wide_ten":@0,@"expand_y":@0}},
        @{@"title":@"16:9 · Expanded", @"values":@{@"widescreen":@1,@"wide_ten":@0,@"expand_y":@1}},
    ];
}
static BOOL valid(NSString *key, id value) {
    if ([key isEqual:@"resolution"] && SinnerIsRenderHeight(value)) return YES;
    return [value isKindOfClass:NSNumber.class] && [options()[key] containsObject:value];
}
NSDictionary *SinnerGraphicsSnapshot(NSDictionary *values) {
    if (![values isKindOfClass:NSDictionary.class]) return nil;
    NSMutableDictionary *snapshot=[NSMutableDictionary dictionary];
    for (NSString *key in options()) {
        if (!valid(key,values[key])) return nil;
        snapshot[key]=@([values[key] integerValue]);
    }
    return snapshot.copy;
}
BOOL SinnerApplyGraphics(NSMutableDictionary *draft, NSDictionary *changes, BOOL metalFX) {
    if (![changes isKindOfClass:NSDictionary.class] || !changes.count) return NO;
    for (NSString *key in changes) if (!valid(key,changes[key])) return NO;
    NSMutableDictionary *result=draft.mutableCopy;
    for (NSString *key in changes) result[key]=@([changes[key] integerValue]);
    if (!SinnerGraphicsSnapshot(result)) return NO;
    if (!metalFX && [result[@"displayFilter"] intValue]==5) result[@"displayFilter"]=@0;
    NSInteger rows=[result[@"resolution"] integerValue];
    if (rows==416 || rows==832) {
        result[@"fsr"]=@0;
        result[@"autoScale"]=@0;
    }
    result[@"camera"]=@(![result[@"widescreen"] boolValue]?0:([result[@"wide_ten"] boolValue]?1:2));
    [draft setDictionary:result];
    return YES;
}
NSString *SinnerGraphicsTarget(NSDictionary *v) {
    NSInteger h=[v[@"resolution"] integerValue],fps=[v[@"frame_rate"] integerValue];
    NSString *height=h==416?@"1×":h==832?@"2×":[NSString stringWithFormat:@"%ldp",(long)h];
    NSString *rate=fps==0?@"Original":fps==1000?@"Unlimited":[NSString stringWithFormat:@"%ld fps",(long)fps];
    if ([v[@"autoScale"] boolValue] && h!=416 && h!=832) height=[@"Up to " stringByAppendingString:height];
    return [NSString stringWithFormat:@"%@  ·  %@",rate,height];
}
// Keep the option list short. The Current section shows all active effects.
NSString *SinnerPresetSubtitle(NSDictionary *preset) {
    if (![preset[@"enabled"] boolValue]) return @"90–120 fps  ·  Requires a 90 Hz or faster display";
    NSDictionary *v=preset[@"values"];
    NSString *detail=[v[@"shadows"] boolValue]?@"Realistic shadows":[v[@"fsr"] boolValue]?@"FSR 1":
        [v[@"mod_detailed"] boolValue]?@"Detailed models":@"Standard models";
    return [NSString stringWithFormat:@"%@  ·  %@",SinnerGraphicsTarget(v),detail];
}
NSString *SinnerGraphicsSummary(NSDictionary *v) {
    NSMutableArray *parts=[NSMutableArray arrayWithObject:SinnerGraphicsTarget(v)];
    if ([v[@"fsr"] boolValue]) [parts addObject:@"FSR 1"];
    else if ([v[@"displayFilter"] intValue]==5) [parts addObject:@"MetalFX"];
    if ([v[@"mod_detailed"] boolValue]) [parts addObject:@"Detailed models"];
    if ([v[@"shadows"] boolValue]) [parts addObject:@"Shadows"];
    if ([v[@"displaySync"] intValue]==1) [parts addObject:@"VSync"];
    if ([v[@"displaySync"] intValue]==2) [parts addObject:@"VSync off if supported"];
    return [parts componentsJoinedByString:@"  ·  "];
}
NSString *SinnerGraphicsLabel(NSDictionary *draft, NSInteger maximumHz) {
    for (NSDictionary *preset in SinnerPresets(maximumHz)) {
        if (![preset[@"enabled"] boolValue]) continue;
        BOOL matches=YES;
        for (NSString *key in preset[@"values"]) {
            if (![draft[@"shadows"] boolValue] && ([key hasPrefix:@"shadows_"] || [key isEqual:@"shadow_strength"])) continue;
            if (![draft[key] isEqual:preset[@"values"][key]]) { matches=NO; break; }
        }
        if (matches) return preset[@"title"];
    }
    return @"Custom";
}
NSString *SinnerFramingLabel(NSDictionary *v) {
    if (![v[@"widescreen"] boolValue]) return @"4:3";
    NSString *aspect=[v[@"wide_ten"] boolValue]?@"16:10":@"16:9";
    return [v[@"expand_y"] boolValue]?[aspect stringByAppendingString:@" expanded"]:aspect;
}
