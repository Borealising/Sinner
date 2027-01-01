#import "SavePanelTools.h"
#import "SettingsFile.h"
#import "GraphicsProfiles.h"
#import "ControllerLayout.h"
extern bool of_spatial_available(void);
extern bool sinner_custom_font(void);
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

@interface FaythOptions (SettingsFiles)
- (void)readSettings:(NSURL *)url;
@end

@implementation FaythOptions (SaveTransfers)
#pragma mark - Files

- (void)clearExchange {
    NSURL *folder=self.exchangeFolder;
    self.exchangeFolder=nil;
    if (folder) [NSFileManager.defaultManager removeItemAtURL:folder error:NULL];
}
- (void)presentExport:(NSArray<NSURL *> *)files {
    UIDocumentPickerViewController *picker=[[UIDocumentPickerViewController alloc]
        initForExportingURLs:files asCopy:YES];
    picker.delegate=self;
    [self presentViewController:picker animated:YES completion:nil];
}
- (void)exportSelection:(NSArray<NSDictionary *> *)items card:(BOOL)card {
    if (SinnerStorageBusy() || self.presentedViewController || self.exchangeFolder || (!card && !items.count)) return;
    NSURL *folder=[NSFileManager.defaultManager.temporaryDirectory URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
    NSProgress *job=[NSProgress discreteProgressWithTotalUnitCount:items.count+(card?1:0)];
    __block NSArray<NSURL *> *copies=nil;
    [self storage:@"Preparing verified copies…" progress:job stop:@"Cancel Export" work:^NSString *(NSError **error){
        copies=[SinnerSaveLibrary.current exportSaves:items includeCard:card toFolder:folder
                                               reader:snapshotReader progress:job error:error];
        return copies?@"":nil;
    } finished:^(NSString *ok,NSString *failure){
        if (!copies) {
            if (!job.cancelled) [self notice:@"Export stopped" message:failure];
            return;
        }
        self.exchangeFolder=folder;
        if (job.cancelled) [self clearExchange];
        else [self presentExport:copies];
    }];
}
- (void)chooseExport {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    NSArray *slots=[lib slots:SinnerNewest];
    NSUInteger cardSlots=[lib.cardSummary[@"slots"] unsignedIntegerValue];
    NSMutableSet *selected=[NSMutableSet set];
    __block BOOL card=NO;
    [self showPanel:@"Export Saves" content:^(FaythOptions *page){
        __weak FaythOptions *owner=page;
        NSMutableArray *items=[NSMutableArray array];
        unsigned long long total=0;
        for (NSDictionary *item in slots) {
            if (![selected containsObject:item[@"slot"]]) continue;
            [items addObject:item];
            total+=[item[@"info"] fileSize];
        }
        UIStackView *s=[page card:@"Save a copy outside Sinner"];
        [page note:@"Select your current card, quick saves or both. Each is a separate file. Labels, locks, favorites and previews stay here." in:s];
        UIButton *export=SinnerAction(@"Export Selected to Files",@"square.and.arrow.up",@"exportSelected",YES,^{
            [owner exportSelection:items card:card];
        });
        export.enabled=items.count || card;
        NSString *summary=[NSString stringWithFormat:@"%lu quick saves  ·  %@",(unsigned long)items.count,bytes(total)];
        subtitle(export,card?[summary stringByAppendingString:@"  +  Memory card"]:summary);
        [s addArrangedSubview:export];
        if (cardSlots) {
            UIButton *check=SinnerAction(@"Current Memory Card",card?@"checkmark.circle.fill":@"circle",@"exportLiveCard",NO,^{
                card=!card;
                [owner render];
            });
            if (card) check.accessibilityTraits|=UIAccessibilityTraitSelected;
            subtitle(check,[NSString stringWithFormat:@"%lu slots  ·  One .sinnercard file",(unsigned long)cardSlots]);
            [s addArrangedSubview:check];
        }
        if (!slots.count && !cardSlots) [page note:@"No saves available yet." in:s];
        if (!slots.count) return;
        s=[page card:@"Quick saves"];
        UIStackView *choices=[UIStackView new];
        choices.axis=UIContentSizeCategoryIsAccessibilityCategory(page.traitCollection.preferredContentSizeCategory)?
            UILayoutConstraintAxisVertical:UILayoutConstraintAxisHorizontal;
        choices.distribution=UIStackViewDistributionFillEqually;
        choices.spacing=8;
        for (NSString *name in @[@"All",@"Favorites",@"None"]) {
            UIButton *choice=SinnerAction(name,nil,[@"select-" stringByAppendingString:name],NO,^{
                [selected removeAllObjects];
                for (NSDictionary *item in slots) {
                    if (![item[@"sizeOK"] boolValue]) continue;
                    if ([name isEqual:@"All"] || ([name isEqual:@"Favorites"] && [item[@"favorite"] boolValue]))
                        [selected addObject:item[@"slot"]];
                }
                [owner render];
            });
            choice.accessibilityLabel=[NSString stringWithFormat:@"Select quick saves · %@",name];
            [choices addArrangedSubview:choice];
        }
        [s addArrangedSubview:choices];
        [page note:@"Allow space for the selected copies. Sinner checks every file before opening Files." in:s];
        NSUInteger end=MIN(page.limit,slots.count);
        for (NSUInteger i=0;i<end;i++) {
            NSDictionary *item=slots[i];
            NSNumber *slot=item[@"slot"];
            BOOL chosen=[selected containsObject:slot];
            UIButton *row=SinnerAction(item[@"title"],chosen?@"checkmark.circle.fill":@"circle",
                [@"export-slot-" stringByAppendingString:slot.stringValue],NO,^{
                    if (chosen) [selected removeObject:slot]; else [selected addObject:slot];
                    [owner render];
                });
            row.enabled=[item[@"sizeOK"] boolValue];
            if (chosen) row.accessibilityTraits|=UIAccessibilityTraitSelected;
            subtitle(row,row.enabled?bytes([item[@"info"] fileSize]):@"Unexpected size  ·  Check this save first");
            [s addArrangedSubview:row];
        }
        if (end<slots.count) [s addArrangedSubview:SinnerAction(@"Show More Saves",@"chevron.down",@"moreExport",NO,^{
            owner.limit+=20;
            [owner render];
        })];
    }];
}
- (UIButton *)exportButton {
    __weak typeof(self) owner=self;
    return SinnerAction(@"Export Saves to Files",@"square.and.arrow.up",@"exportSaves",NO,^{ [owner chooseExport]; });
}
- (void)importSelection:(NSArray<NSURL *> *)urls {
    __weak typeof(self) owner=self;
    NSString *message=[NSString stringWithFormat:@"Check %lu files and add each readable quick save to a new slot? If you stop, completed imports will stay. Existing saves won’t be replaced.",(unsigned long)urls.count];
    [self confirm:@"Import quick saves?" message:message action:@"Import" perform:^{
        NSProgress *job=[NSProgress discreteProgressWithTotalUnitCount:urls.count];
        __block NSDictionary *report=nil;
        [owner storage:@"Checking and importing…" progress:job stop:@"Stop After This File" work:^NSString *(NSError **error){
            report=[SinnerSaveLibrary.current importSaves:urls reader:snapshotReader progress:job];
            return @"";
        } finished:^(NSString *ok,NSString *failure){
            NSArray *failed=report[@"failed"];
            NSUInteger added=[report[@"added"] count];
            NSMutableString *text=[NSMutableString stringWithFormat:@"%lu imported  ·  %lu failed  ·  %@ skipped",
                (unsigned long)added,(unsigned long)failed.count,report[@"remaining"]];
            if (added) owner.saveOrder=SinnerNewest;
            if (failed.count) {
                [text appendString:@"\n\nCheck storage and these files before trying again."];
                for (NSUInteger i=0;i<MIN(failed.count,5);i++) [text appendFormat:@"\n%@",failed[i]];
                if (failed.count>5) [text appendFormat:@"\n…and %lu more.",(unsigned long)(failed.count-5)];
            }
            [owner returnWithTitle:@"Quick save import" message:text];
        }];
    }];
}
- (void)exportItem:(NSDictionary *)item card:(BOOL)card {
    if (SinnerStorageBusy() || self.presentedViewController || self.exchangeFolder) return;
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    NSFileManager *fm=NSFileManager.defaultManager;
    NSURL *folder=[fm.temporaryDirectory URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
    if (![fm createDirectoryAtURL:folder withIntermediateDirectories:NO attributes:nil error:NULL]) {
        [self notice:@"Could not export" message:@"Check available storage and try again."];
        return;
    }
    self.exchangeFolder=folder;
    NSString *name=card?[item[@"name"] stringByAppendingPathExtension:@"sinnercard"]:
        [NSString stringWithFormat:@"Sinner-Slot-%@.ffxsnap",item[@"slot"]];
    NSURL *file=[folder URLByAppendingPathComponent:name];
    [self storage:@"Preparing a copy…" work:^NSString *(NSError **error){
        BOOL ok=card?[lib exportCard:item to:file.path error:error]:
            (checkedSave(lib,item,error) && [lib exportSnapshot:item to:file.path error:error]);
        return ok?@"":nil;
    } finished:^(NSString *ok,NSString *failure){
        if (!ok) {
            [self clearExchange];
            [self notice:@"Could not export" message:failure];
            return;
        }
        [self presentExport:@[file]];
    }];
}
- (void)importFile:(BOOL)card {
    if (SinnerStorageBusy() || self.presentedViewController || self.exchangeFolder) return;
    self.importingCard=card;
    UTType *type=[UTType typeWithFilenameExtension:card?@"sinnercard":@"ffxsnap"];
    // The system finishes downloading the selected file and hands the app
    // a copy. We never move, edit or delete a URL supplied by the picker.
    UIDocumentPickerViewController *picker=[[UIDocumentPickerViewController alloc]
        initForOpeningContentTypes:@[type?:UTTypeData] asCopy:YES];
    picker.allowsMultipleSelection=!card;
    picker.delegate=self;
    [self presentViewController:picker animated:YES completion:nil];
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker {
    self.settingsPicker=nil;
    [self clearExchange];
}
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    if (self.exchangeFolder) {
        [self clearExchange];
        return;
    }
    if (picker==self.settingsPicker) {
        self.settingsPicker=nil;
        if (urls.count==1) [self readSettings:urls.firstObject];
        return;
    }
    if (!self.importingCard && urls.count>1) {
        [self importSelection:urls.copy];
        return;
    }
    NSURL *file=urls.firstObject;
    if (!file.isFileURL || urls.count!=1) return;
    BOOL card=self.importingCard;
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    [self storage:@"Checking the file…" work:^NSString *(NSError **error){
        if (card) {
            NSString *backup=[lib importCard:file.path error:error];
            return backup?@"The card was added to Card Backups. Restore it before Play to use it. Your active card is unchanged.":nil;
        }
        NSNumber *n=[lib importSnapshot:file.path check:^BOOL(NSString *path){
            return sinner_check_snapshot(path.fileSystemRepresentation)!=0;
        } error:error];
        return n?[NSString stringWithFormat:@"Added quick save #%@. No existing slot was replaced.",n]:nil;
    } finished:^(NSString *ok,NSString *failure){
        if (ok && !card) self.saveOrder=SinnerNewest;
        [self returnWithTitle:ok?@"Imported":@"Could not import" message:ok?:failure];
    }];
}

@end

@implementation FaythOptions (SettingsFiles)
- (void)readSettings:(NSURL *)url {
    if (!url.isFileURL) return;
    __block NSDictionary *doc=nil;
    NSArray *catalogue=self.bindings;
    __weak typeof(self) owner=self;
    [self storage:@"Checking settings…" work:^NSString *(NSError **error) {
        doc=SinnerDecodeSettings(SinnerReadSettingsFile(url),catalogue);
        return doc?@"":nil;
    } finished:^(NSString *outcome,NSString *error) {
        if (!doc) {
            [owner notice:@"Settings unchanged" message:@"Choose a compatible Sinner settings JSON file up to 64 KB."];
            return;
        }
        NSDictionary *v=doc[@"values"];
        NSUInteger count=[doc[@"controllers"] count]-1;
        NSString *text=[NSString stringWithFormat:@"%@\n%@\nShared layout and %lu controller overrides\n\nReplace your draft, including shortcuts and gameplay options? Review the changes before Play or Resume. Revert discards all pending edits.",
            SinnerGraphicsTarget(v),SinnerFramingLabel(v),(unsigned long)count];
        [owner confirm:@"Import Settings?" message:text action:@"Use Settings" perform:^{
            if (!SinnerStageSettings(doc,owner.values,owner.layouts,owner.bindings,of_spatial_available(),
                                     sinner_custom_font(),owner.voices,owner.packs)) {
                [owner returnWithTitle:@"Settings unchanged" message:@"This file contains an incompatible value."];
                return;
            }
            for (FaythOptions *page in owner.navigationController.viewControllers) {
                page.lastHeight=SinnerIsRenderHeight(v[@"resolution"])?v[@"resolution"]:nil;
            }
            BOOL fallback=NO;
            for (NSString *key in v) if (![v[key] isEqual:owner.values[key]]) fallback=YES;
            [owner returnWithTitle:@"Settings ready" message:fallback?
                @"Some options were unavailable on this iPad. Review display, fonts and language before continuing.":
                @"Review the changes in Glass. Choose Play or Resume to keep them, or Revert to undo all pending edits."];
        }];
    }];
}
@end

@implementation FaythOptions (SettingsTransfer)
- (void)openSettingsTransfer {
    [self showPanel:@"Transfer Settings" content:^(FaythOptions *page) {
        __weak FaythOptions *owner=page;
        UIStackView *box=[page card:@"Current settings"];
        [page note:@"Move graphics, audio, language, touch controls, controller layouts, shortcuts and gameplay options between installations." in:box];
        [box addArrangedSubview:SinnerAction(@"Export to Files",@"square.and.arrow.up",@"exportSettings",YES,^{
            if (!owner || SinnerStorageBusy() || owner.presentedViewController || owner.exchangeFolder) return;
            NSData *data=SinnerEncodeSettings(owner.values,owner.layouts,owner.bindings);
            if (!data) {
                [owner notice:@"Settings unavailable" message:@"Review your current settings and shortcuts, then try again."];
                return;
            }
            NSFileManager *fm=NSFileManager.defaultManager;
            NSURL *folder=[fm.temporaryDirectory URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
            NSURL *file=[folder URLByAppendingPathComponent:@"Sinner-Settings.json"];
            if (![fm createDirectoryAtURL:folder withIntermediateDirectories:NO attributes:nil error:NULL]) {
                [owner notice:@"Could not export" message:@"Check available storage and try again."];
                return;
            }
            owner.exchangeFolder=folder;
            if (![data writeToURL:file options:NSDataWritingAtomic error:NULL]) {
                [owner clearExchange];
                [owner notice:@"Could not export" message:@"Check available storage and try again."];
                return;
            }
            [owner presentExport:@[file]];
        })];
        [box addArrangedSubview:SinnerAction(@"Import from Files",@"square.and.arrow.down",@"importSettings",NO,^{
            if (!owner || SinnerStorageBusy() || owner.presentedViewController || owner.exchangeFolder) return;
            UIDocumentPickerViewController *picker=[[UIDocumentPickerViewController alloc]
                initForOpeningContentTypes:@[UTTypeJSON] asCopy:YES];
            picker.delegate=owner;
            owner.settingsPicker=picker;
            [owner presentViewController:picker animated:YES completion:nil];
        })];
        [page note:@"Export includes your current edits. Saves, named presets, font files, playtime, automatic backups and update preferences stay on this iPad." in:box];
    }];
}
@end
