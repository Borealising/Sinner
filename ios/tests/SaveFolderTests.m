#import "SaveFolders.h"
#import "SaveLibrary.h"

// Only this fixture process changes its launch environment.
@interface SinnerSaveFolders (Testing)
- (BOOL)prepare;
@end

int main(int argc, const char **argv) {
    @autoreleasepool {
        assert(argc==2);
        NSFileManager *files=NSFileManager.defaultManager;
        NSString *base=[@(argv[1]) stringByAppendingPathComponent:@"Documents"];
        NSString *parent=[base stringByAppendingPathComponent:@"Save Folders"];
        assert([files createDirectoryAtPath:base withIntermediateDirectories:NO attributes:nil error:NULL]);
        NSString *suite=NSUUID.UUID.UUIDString;
        NSUserDefaults *defaults=[[NSUserDefaults alloc] initWithSuiteName:suite];
        SinnerSaveFolders *a=[[SinnerSaveFolders alloc] initWithDocuments:base defaults:defaults];
        assert([a prepare] && [a.active isEqual:@""] && [a.choices isEqual:@[@""]]);
        assert(![files fileExistsAtPath:parent]);
        NSString *original=[base stringByAppendingPathComponent:@"states"];
        assert([files createDirectoryAtPath:original withIntermediateDirectories:NO attributes:nil error:NULL]);
        NSString *marker=[original stringByAppendingPathComponent:@"original"];
        assert([@"intact" writeToFile:marker atomically:YES encoding:NSUTF8StringEncoding error:NULL]);
        NSString *first=[a create], *second=[a create];
        assert(first && second && ![first isEqual:second]);
        assert(([a.choices isEqual:@[@"",first,second]]));
        assert([a select:first] && [a.active isEqual:@""] && [a.selected isEqual:first]);
        for (NSString *name in @[@"..",@".hidden",@"../states",@"a/b",@"a\\b",@"\n",@"missing"])
            assert(![a select:name]);
        assert([a.selected isEqual:first]);

        // A new process would reconstruct the selected paths at launch.
        SinnerSaveFolders *b=[[SinnerSaveFolders alloc] initWithDocuments:base defaults:defaults];
        assert([b prepare] && [b.active isEqual:first]);
        NSString *root=[b location:first];
        SinnerSaveLibrary *library=SinnerSaveLibrary.current;
        assert([library.directory isEqual:[[root stringByAppendingPathComponent:@"states"] stringByStandardizingPath]]);
        assert([library.card isEqual:[[root stringByAppendingPathComponent:@"memcard0"] stringByStandardizingPath]]);
        assert(library.recentSlots.count==0 && library.cardBackups.count==0);
        assert([b select:second] && [b.active isEqual:first]);
        assert([SinnerSaveLibrary.current.card isEqual:library.card]);
        assert([[NSString stringWithContentsOfFile:marker encoding:NSUTF8StringEncoding error:NULL] isEqual:@"intact"]);

        // Links at every boundary and a missing selection must fail closed.
        NSString *redirect=[parent stringByAppendingPathComponent:@"redirect"];
        assert([files createSymbolicLinkAtPath:redirect withDestinationPath:base error:NULL]);
        assert(![b select:@"redirect"]);
        NSString *other=[b location:second];
        NSString *card=[other stringByAppendingPathComponent:@"memcard0"];
        assert([files createSymbolicLinkAtPath:card withDestinationPath:original error:NULL]);
        assert(![b location:second] && ![b.choices containsObject:second]);
        assert(![[[SinnerSaveFolders alloc] initWithDocuments:base defaults:defaults] prepare]);
        assert([files removeItemAtPath:card error:NULL]);
        assert([files moveItemAtPath:other toPath:[other stringByAppendingString:@" away"] error:NULL]);
        assert(![[[SinnerSaveFolders alloc] initWithDocuments:base defaults:defaults] prepare]);
        assert([b select:@""] && !b.selected.length);
        assert([files moveItemAtPath:parent toPath:[parent stringByAppendingString:@" away"] error:NULL]);
        assert([files createSymbolicLinkAtPath:parent withDestinationPath:base error:NULL]);
        assert(![b create] && [b.choices isEqual:@[@""]]);
        [defaults removePersistentDomainForName:suite];
        puts("Save folder selection, restart, missing paths, links and isolation passed.");
    }
}
