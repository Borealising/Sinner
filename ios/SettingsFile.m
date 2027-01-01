#import "SettingsFile.h"
#import "ControllerLayout.h"
#import "GraphicsProfiles.h"
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

static const NSUInteger maximumBytes=64*1024;
static BOOL integer(id value, NSInteger minimum, NSInteger maximum) {
    if (![value isKindOfClass:NSNumber.class]) return NO;
    NSInteger n=[value integerValue];
    return n>=minimum && n<=maximum && [value isEqualToNumber:@(n)];
}

// One allowlist for writing and reading. Paths, account data, per-device
// identifiers, named profiles and the history of this install stay local.
static NSDictionary *portableValues(NSDictionary *v, NSArray *bindings) {
    if (![v isKindOfClass:NSDictionary.class]) return nil;
    NSMutableDictionary *out=SinnerGraphicsSnapshot(v).mutableCopy;
    if (!out) return nil;
    for (NSString *key in @[@"menu_hint",@"font_subtitles",@"font_icons",@"font_menus",@"japanese_voices",
        @"mod_sensor",@"mod_ap_all",@"mod_skip",@"mod_speed_music",@"mod_speed_cut",@"cheat_al_bhed",
        @"hideButtons",@"showSticks",@"hapticTouch",@"hideGamepad",@"hideKeyboard",@"nativeText",@"extraAudioBuffer"]) {
        if (!integer(v[key],0,1)) return nil;
        out[key]=@([v[key] integerValue]);
    }
    NSDictionary *limits=@{@"fps_counter":@4,@"font":@9,@"language":@5,@"padOpacity":@100,
                           @"volume":@100,@"music":@100,@"effects":@100,@"voices":@100};
    for (NSString *key in limits) {
        if (!integer(v[key],[key isEqual:@"padOpacity"]?15:0,[limits[key] integerValue])) return nil;
        out[key]=@([v[key] integerValue]);
    }
    NSArray *rates=@[@100,@150,@200,@300,@500,@1000];
    NSDictionary *choices=@{@"mod_encounters":@[@0,@50,@100,@200],@"mod_speed":@[@100,@150,@200,@300,@400,@600,@800],
        @"mod_damage":rates,@"mod_defense":rates,@"mod_ap":rates,@"mod_enemies":@[@50,@100,@150,@200,@300]};
    for (NSString *key in choices) {
        if (![choices[key] containsObject:v[key]]) return nil;
        out[key]=@([v[key] integerValue]);
    }
    NSMutableArray *used=[NSMutableArray array];
    for (NSArray *entry in bindings) {
        NSString *key=entry.firstObject;
        if (![key isEqual:@"mod_buttons"] && ![key hasPrefix:@"shortcut_"]) return nil;
        if (!integer(v[key],0,UINT16_MAX)) return nil;
        uint16_t mask=[v[key] unsignedShortValue];
        // Reserve Select, Start and the D-pad. Equal or overlapping
        // subsets must never turn a hold into a second load shortcut.
        if ((mask & 0x00f9) || (!mask && [key isEqual:@"mod_buttons"])) return nil;
        if (mask) {
            for (NSNumber *other in used) {
                uint16_t m=other.unsignedShortValue;
                if ((m&mask)==m || (m&mask)==mask) return nil;
            }
            [used addObject:@(mask)];
        }
        out[key]=@(mask);
    }
    if (!out[@"mod_buttons"]) return nil;
    return out.copy;
}

NSData *SinnerEncodeSettings(NSDictionary *values, SinnerLayoutDraft *layouts, NSArray *bindings) {
    NSDictionary *clean=portableValues(values,bindings);
    if (!clean || !SinnerLayoutSnapshot(values)) return nil;
    NSDictionary *pads=[layouts portableLayouts:values];
    if (!pads) return nil;
    NSDictionary *file=@{@"format":@"Sinner.Settings",@"version":@1,@"values":clean,@"controllers":pads};
    NSData *data=[NSJSONSerialization dataWithJSONObject:file
        options:NSJSONWritingPrettyPrinted|NSJSONWritingSortedKeys error:NULL];
    return data.length && data.length<=maximumBytes ? data : nil;
}

NSData *SinnerReadSettingsFile(NSURL *url) {
    if (!url.isFileURL) return nil;
    int fd=open(url.fileSystemRepresentation,O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC);
    if (fd<0) return nil;
    NSFileHandle *file=[[NSFileHandle alloc] initWithFileDescriptor:fd closeOnDealloc:YES];
    struct stat info;
    NSData *data=nil;
    if (!fstat(fd,&info) && S_ISREG(info.st_mode) && info.st_nlink==1 && info.st_size>0 &&
        info.st_size<=(off_t)maximumBytes) {
        data=[file readDataUpToLength:maximumBytes+1 error:NULL];
        if (data.length!=(NSUInteger)info.st_size) data=nil;
    }
    [file closeAndReturnError:NULL];
    return data;
}

NSDictionary *SinnerDecodeSettings(NSData *data, NSArray *bindings) {
    if (!data.length || data.length>maximumBytes) return nil;
    NSDictionary *doc=[NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
    if (![doc isKindOfClass:NSDictionary.class] || doc.count!=4 ||
        ![doc[@"format"] isEqual:@"Sinner.Settings"] || ![doc[@"version"] isEqual:@1] ||
        ![doc[@"controllers"] isKindOfClass:NSDictionary.class]) return nil;
    NSDictionary *clean=portableValues(doc[@"values"],bindings);
    if (!clean || ![clean isEqual:doc[@"values"]]) return nil;
    // Validate controller maps in a disposable draft without touching preferences.
    SinnerLayoutDraft *probe=[[SinnerLayoutDraft alloc] initWithDefaults:nil];
    if (![probe stageLayouts:doc[@"controllers"] values:[NSMutableDictionary dictionary]]) return nil;
    return doc;
}

BOOL SinnerStageSettings(NSDictionary *document, NSMutableDictionary *draft, SinnerLayoutDraft *layouts,
                         NSArray *bindings, BOOL metal, BOOL font, BOOL voices, uint32_t packs) {
    if (![document isKindOfClass:NSDictionary.class] || ![document[@"format"] isEqual:@"Sinner.Settings"] ||
        ![document[@"version"] isEqual:@1] || document.count!=4) return NO;
    NSDictionary *v=portableValues(document[@"values"],bindings);
    if (!v || ![v isEqual:document[@"values"]]) return NO;
    NSMutableDictionary *next=draft.mutableCopy;
    [next addEntriesFromDictionary:v];
    if (!SinnerApplyGraphics(next,SinnerGraphicsSnapshot(v),metal)) return NO;
    if (!font && [v[@"font"] integerValue]==9) next[@"font"]=@0;
    if (!voices) next[@"japanese_voices"]=@0;
    unsigned int language=[v[@"language"] unsignedIntValue];
    if (language && language!=((packs>>8)&7) && !(packs&(1u<<language))) next[@"language"]=@0;
    if (![layouts stageLayouts:document[@"controllers"] values:next]) return NO;
    [draft setDictionary:next];
    return YES;
}
