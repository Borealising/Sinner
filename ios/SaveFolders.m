#import "SaveFolders.h"
#import <errno.h>
#import <sys/stat.h>

// Store the relative folder name, never an app-container path. Re-signing
// can change the app container even for an in-place update.
static NSString *const selectionKey=@"sinnerSaveFolder";
static SinnerSaveFolders *current;
static BOOL safeDirectory(NSString *path, BOOL optional) {
    if (!path.length) return NO;
    struct stat info;
    if (lstat(path.fileSystemRepresentation,&info)==0) return S_ISDIR(info.st_mode);
    return optional && errno==ENOENT;
}

@implementation SinnerSaveFolders {
    NSString *_documents, *_parent;
    NSUserDefaults *_defaults;
}

+ (instancetype)current { return current; }

- (instancetype)initWithDocuments:(NSString *)documents defaults:(NSUserDefaults *)defaults {
    if (!(self=[super init])) return nil;
    _documents=documents.copy;
    _parent=[documents stringByAppendingPathComponent:@"Save Folders"];
    _defaults=defaults;
    return self;
}

- (NSString *)selected {
    id name=[_defaults objectForKey:selectionKey];
    if (!name) return @"";
    return [name isKindOfClass:NSString.class] ? name : nil;
}

- (NSString *)location:(NSString *)name {
    if (![name isKindOfClass:NSString.class] || name.length>80 || [name hasPrefix:@"."] ||
        [name containsString:@"/"] || [name containsString:@"\\"] ||
        [name rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location!=NSNotFound) return nil;
    NSString *root=_documents;
    if (name.length) {
        if (!safeDirectory(_parent,NO)) return nil;
        root=[_parent stringByAppendingPathComponent:name];
    }
    if (!safeDirectory(root,NO)) return nil;
    for (NSString *component in @[@"states",@"states/Recovery",@"memcard0",@"Card Backups"]) {
        if (!safeDirectory([root stringByAppendingPathComponent:component],YES)) return nil;
    }
    return root;
}

- (NSArray<NSString *> *)choices {
    NSMutableArray *out=[NSMutableArray array];
    if ([self location:@""]) [out addObject:@""];
    if (safeDirectory(_parent,NO)) {
        NSArray *files=[NSFileManager.defaultManager contentsOfDirectoryAtPath:_parent error:NULL];
        for (NSString *folder in [files sortedArrayUsingSelector:@selector(localizedStandardCompare:)])
            if ([self location:folder]) [out addObject:folder];
    }
    return out.copy;
}

- (NSString *)create {
    if (mkdir(_parent.fileSystemRepresentation,0700) && errno!=EEXIST) return nil;
    if (!safeDirectory(_parent,NO)) return nil;
    for (int index=1; index<=999; index++) {
        NSString *name=[NSString stringWithFormat:@"Playthrough %d",index];
        NSString *dir=[_parent stringByAppendingPathComponent:name];
        if (mkdir(dir.fileSystemRepresentation,0700)==0) return name;
        if (errno!=EEXIST) return nil;
    }
    return nil;
}

- (BOOL)select:(NSString *)name {
    if (![self location:name]) return NO;
    if (name.length) [_defaults setObject:name forKey:selectionKey];
    else [_defaults removeObjectForKey:selectionKey];
    return YES;
}

- (BOOL)prepare {
    NSString *name=self.selected;
    NSString *root=[self location:name];
    if (!root) return NO;
    if (name.length) {
        NSString *states=[root stringByAppendingPathComponent:@"states"];
        NSString *card=[root stringByAppendingPathComponent:@"memcard0"];
        if (setenv("FFX_STATES",states.fileSystemRepresentation,1)) return NO;
        if (setenv("FFX_MC_DIR",card.fileSystemRepresentation,1)) {
            unsetenv("FFX_STATES");
            return NO;
        }
    }
    _active=name.copy;
    return YES;
}
@end

BOOL SinnerPrepareSaveFolder(void) {
    if (!current) {
        // An isolated developer run must never see a player's selected folder.
        if (getenv("FFX_MC_DIR") || getenv("FFX_STATES") || getenv("FFX_DATA_DIR")) return YES;
        NSString *documents=NSSearchPathForDirectoriesInDomains(NSDocumentDirectory,NSUserDomainMask,YES).firstObject;
        current=[[SinnerSaveFolders alloc] initWithDocuments:documents defaults:NSUserDefaults.standardUserDefaults];
    }
    return current.active!=nil || [current prepare];
}
