#import "SavePanelTools.h"
#import "SaveFolders.h"

static BOOL saving;
static NSProgress *activeSaveJob;
void SinnerCancelSaveJob(void) { [activeSaveJob cancel]; }
BOOL SinnerStorageBusy(void) { return saving; }
static NSString *when(NSDate *date) {
    return [NSDateFormatter localizedStringFromDate:date dateStyle:NSDateFormatterMediumStyle
                                         timeStyle:NSDateFormatterMediumStyle];
}
static UIImage *previewImage(NSString *path) {
    NSString *file=[path.stringByDeletingPathExtension stringByAppendingPathExtension:@"ppm"];
    NSDictionary *a=[NSFileManager.defaultManager attributesOfItemAtPath:file error:NULL];
    if(![a.fileType isEqual:NSFileTypeRegular] || a.fileSize>100000) return nil;
    NSData *data=[NSData dataWithContentsOfFile:file];
    for(int h=112;h<=150;h+=38) {
        NSData *header=[[NSString stringWithFormat:@"P6\n200 %d\n255\n",h] dataUsingEncoding:NSASCIIStringEncoding];
        if(data.length!=header.length+600*h || memcmp(data.bytes,header.bytes,header.length)) continue;
        NSData *rgb=[data subdataWithRange:NSMakeRange(header.length,600*h)];
        CGDataProviderRef provider=CGDataProviderCreateWithCFData((__bridge CFDataRef)rgb);
        CGColorSpaceRef cs=CGColorSpaceCreateDeviceRGB();
        CGImageRef im=CGImageCreate(200,h,8,24,600,cs,(CGBitmapInfo)kCGImageAlphaNone,provider,NULL,true,kCGRenderingIntentDefault);
        UIImage *thumb=im?[UIImage imageWithCGImage:im scale:2 orientation:UIImageOrientationUp]:nil;
        if(im) CGImageRelease(im);
        CGColorSpaceRelease(cs); CGDataProviderRelease(provider);
        return thumb;
    }
    return nil;
}

static void showPreview(UIButton *button, NSDictionary *item) {
    UIImage *image=previewImage(item[@"path"]);
    if (image) {
        UIButtonConfiguration *config=button.configuration;
        config.image=[image imageWithRenderingMode:UIImageRenderingModeAlwaysOriginal];
        config.imagePadding=12;
        button.configuration=config;
    }
}
static BOOL originalImport(NSDictionary *item) {
    NSDictionary *now=[NSFileManager.defaultManager attributesOfItemAtPath:item[@"path"] error:NULL];
    NSDictionary *then=item[@"info"];
    return [now.fileType isEqual:NSFileTypeRegular] && [now.fileModificationDate isEqual:item[@"date"]] &&
           now.fileSize==then.fileSize && now.fileSystemFileNumber==then.fileSystemFileNumber;
}
@implementation FaythOptions (SaveWork)

// Keep the emulated machine paused through the whole operation. Only the
// main queue touches UIKit. Cancel, Escape and Select cannot resume early.
- (void)storage:(NSString *)title work:(NSString *(^)(NSError **error))work
       finished:(void (^)(NSString *outcome, NSString *failure))finished {
    [self storage:title progress:nil stop:nil work:work finished:finished];
}
- (void)storage:(NSString *)title progress:(NSProgress *)job stop:(NSString *)stop work:(NSString *(^)(NSError **error))work
       finished:(void (^)(NSString *outcome, NSString *failure))finished {
    if (saving || !self.navigationController) return;
    saving=YES;
    activeSaveJob=job;
    UIView *host=self.navigationController.view;
    UIGestureRecognizer *back=self.navigationController.interactivePopGestureRecognizer;
    BOOL interactive=back.enabled;
    back.enabled=NO;
    // A batch may stop between files. A single write or restore must finish.
    host.userInteractionEnabled=job!=nil;
    UIView *shade=[[UIView alloc] initWithFrame:host.bounds];
    shade.autoresizingMask=UIViewAutoresizingFlexibleWidth|UIViewAutoresizingFlexibleHeight;
    shade.backgroundColor=[UIColor.blackColor colorWithAlphaComponent:.76];
    UIActivityIndicatorView *spinner=[[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    spinner.color=UIColor.whiteColor;
    [spinner startAnimating];
    UILabel *note=[UILabel new];
    note.text=title; note.numberOfLines=0; note.textColor=UIColor.whiteColor;
    note.font=[UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
    UIStackView *line=SinnerPair(spinner,note);
    if (job) {
        shade.accessibilityViewIsModal=YES;
        UIProgressView *bar=[UIProgressView new];
        bar.observedProgress=job;
        bar.accessibilityLabel=title;
        UIButton *cancel=SinnerAction(stop,@"xmark",@"cancelSaveJob",NO,^{ [job cancel]; });
        __weak UIButton *control=cancel;
        __weak UILabel *status=note;
        job.cancellationHandler=^{
            dispatch_async(dispatch_get_main_queue(),^{
                control.enabled=NO;
                status.text=@"Stopping after this file…";
            });
        };
        line=[[UIStackView alloc] initWithArrangedSubviews:@[line,bar,cancel]];
        line.axis=UILayoutConstraintAxisVertical;
        line.spacing=18;
    }
    line.translatesAutoresizingMaskIntoConstraints=NO;
    [shade addSubview:line];
    [NSLayoutConstraint activateConstraints:@[
        [line.centerXAnchor constraintEqualToAnchor:shade.centerXAnchor],
        [line.centerYAnchor constraintEqualToAnchor:shade.centerYAnchor],
        [line.widthAnchor constraintLessThanOrEqualToAnchor:shade.widthAnchor constant:-24]]];
    [host addSubview:shade];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0), ^{
        @autoreleasepool {
            NSError *error=nil;
            NSString *result=work(&error);
            NSString *detail=error.localizedDescription?:@"Check free space and try again.";
            dispatch_async(dispatch_get_main_queue(), ^{
                [shade removeFromSuperview];
                host.userInteractionEnabled=YES;
                back.enabled=interactive;
                job.cancellationHandler=nil;
                activeSaveJob=nil;
                saving=NO;
                finished(result,result?nil:detail);
            });
        }
    });
}
- (void)returnWithTitle:(NSString *)title message:(NSString *)message {
    [self.navigationController popToViewController:self animated:NO];
    [self render];
    if (message) [self notice:title message:message];
}
@end

@implementation FaythOptions (SavePanels)

#pragma mark - Quick saves

- (void)slotAction:(int)action item:(NSDictionary *)item {
    NSString *verb=action==5?@"Replace":action==0?@"Move to Recovery":@"Load";
    NSString *kind=action==8?@"PCSX2 state":@"quick save";
    NSString *warning=action==5?@"Sinner will copy this save to Recovery before replacing it with your current game.":
        action==0?@"The save and its preview will move to Recovery. You can restore it to a new slot later.":
        @"Loading will discard unsaved progress. Your memory card will stay unchanged.";
    NSString *title=action==0?@"Remove quick save?":[NSString stringWithFormat:@"%@ %@?",verb,kind];
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    __weak typeof(self) owner=self;
    [self confirm:title message:[NSString stringWithFormat:@"%@\n\n%@",item[@"title"],warning] action:verb perform:^{
        BOOL current=action==8?originalImport(item):[lib isCurrent:item];
        if (!current) {
            [owner returnWithTitle:@"Save changed" message:@"Reopen the list and select the file again."];
        } else if (action==0 || action==5) {
            [owner storage:@"Protecting your save…" work:^NSString *(NSError **error){
                return [lib archive:item remove:action==0 error:error]?@"":nil;
            } finished:^(NSString *ok,NSString *failure){
                if (ok && action==5 && [lib isCurrent:item]) [owner finishSave:action item:item];
                else if (ok && !action) [owner returnWithTitle:nil message:nil];
                else [owner returnWithTitle:@"Save unchanged" message:failure?:@"Reopen the list and try again."];
            }];
        } else if (action==8) {
            [owner finishSave:action item:item];
        } else {
            // Validate before closing Glass so a bad selection at launch
            // leaves the player on the save list, with their draft intact.
            [owner storage:@"Checking quick save…" work:^NSString *(NSError **error){
                return checkedSave(lib,item,error);
            } finished:^(NSString *ok,NSString *failure){
                if (ok && [lib isCurrent:item]) [owner finishSave:action item:item];
                else [owner returnWithTitle:@"Cannot load" message:failure?:@"This file changed. Reopen the list."];
            }];
        }
    }];
}
- (void)offerLatest:(NSArray<NSDictionary *> *)results {
    NSDictionary *row=results.lastObject, *item=row[@"snapshot"];
    if (!item || [row[@"status"] unsignedIntValue]==SinnerUnreadable) {
        [self notice:@"No readable quick save" message:@"Your files are unchanged. Check Quick Load → Recovery, or load a memory card save from the title screen."];
        return;
    }
    BOOL fallback=results.count>1;
    NSString *intro=fallback?[NSString stringWithFormat:@"%lu newer %@ failed the file check. Nothing was changed.\n\n",
        (unsigned long)(results.count-1),results.count==2?@"save":@"saves"]:@"";
    NSString *message=[NSString stringWithFormat:@"%@%@\n%@\n%@\n\nYour memory card will stay unchanged.",
        intro,item[@"title"],when(item[@"date"]),row[@"detail"]];
    __weak typeof(self) owner=self;
    [self confirm:fallback?@"Load an earlier save?":@"Load latest quick save?"
        message:message action:[NSString stringWithFormat:@"Load Slot #%@",item[@"slot"]] perform:^{
            // The runtime validates the actual bytes again before loading.
            if ([SinnerSaveLibrary.current isCurrent:item]) [owner finishSave:4 item:item];
            else [owner returnWithTitle:@"Save changed" message:@"Check your saves again before continuing."];
        }];
}

- (void)showChecks:(NSArray<NSDictionary *> *)results {
    if (!results.count) {
        [self notice:@"No saves found" message:@"Save at a sphere or choose Quick Save during play."];
        return;
    }
    __weak typeof(self) owner=self;
    NSMutableArray *issues=[NSMutableArray array], *passed=[NSMutableArray array];
    NSUInteger legacy=0;
    for (NSDictionary *row in results) {
        SinnerSaveStatus status=[row[@"status"] unsignedCharValue];
        if (status==SinnerLayoutOnly) legacy++;
        [status==SinnerUnreadable?issues:passed addObject:row];
    }
    NSArray *rows=[issues arrayByAddingObjectsFromArray:passed];
    NSString *summary=[NSString stringWithFormat:@"%lu need review  ·  %lu checksummed  ·  %lu layout only",
        (unsigned long)issues.count,(unsigned long)(passed.count-legacy),(unsigned long)legacy];
    [self showPanel:@"Save Check" content:^(FaythOptions *page){
        UIStackView *s=[page card:summary];
        [page note:@"No files were changed. Layout checks can miss damage inside a save. A file check cannot confirm gameplay." in:s];
        if (issues.count) [page note:@"Review the flagged entries first. Keep an older copy until you’ve played from the save you want." in:s];
        NSUInteger end=MIN(page.limit,rows.count);
        for (NSUInteger i=0;i<end;i++) {
            NSDictionary *row=rows[i], *snapshot=row[@"snapshot"], *backup=row[@"backup"];
            SinnerSaveStatus status=[row[@"status"] unsignedCharValue];
            NSString *icon=status==SinnerUnreadable?@"exclamationmark.triangle":status==SinnerLayoutOnly?@"doc.text":@"checkmark.shield";
            if (!snapshot && ![backup[@"kind"] length]) {
                [page note:[NSString stringWithFormat:@"%@\n%@",row[@"title"],row[@"detail"]] in:s];
                continue;
            }
            UIButton *entry=SinnerAction(row[@"title"],icon,[NSString stringWithFormat:@"check-%lu",(unsigned long)i],NO,^{
                if (backup) [owner reviewCard:backup];
                else if (![SinnerSaveLibrary.current isCurrent:snapshot])
                    [owner returnWithTitle:@"Save changed" message:@"Run the check again to refresh the list."];
                else if (snapshot[@"archive"]) [owner reviewRecovery:snapshot];
                else [owner manage:snapshot];
            });
            if (status==SinnerUnreadable) entry.tintColor=UIColor.systemOrangeColor;
            subtitle(entry,row[@"detail"]);
            [s addArrangedSubview:entry];
        }
        __weak FaythOptions *review=page;
        if (end<rows.count) [s addArrangedSubview:SinnerAction(@"Show More Results",@"chevron.down",@"moreChecks",NO,^{
            review.limit+=20;
            [review render];
        })];
    }];
}

- (void)checkSaves:(BOOL)latest {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    NSProgress *job=[NSProgress discreteProgressWithTotalUnitCount:1];
    __block NSArray *rows=nil;
    [self storage:latest?@"Finding your latest readable save…":@"Checking saves and backups…" progress:job stop:@"Cancel Check"
        work:^NSString *(NSError **error){
            rows=[lib checkSaves:job latestOnly:latest reader:snapshotReader update:^(NSUInteger done,NSUInteger total){
                job.totalUnitCount=MAX(1,total);
                job.completedUnitCount=done;
            }];
            return @"";
        } finished:^(NSString *ok,NSString *failure){
            if (!rows || job.cancelled) return;
            if (latest) [self offerLatest:rows];
            else [self showChecks:rows];
        }];
}
- (UIButton *)checkButton {
    __weak typeof(self) owner=self;
    return SinnerAction(@"Check All Saves",@"checkmark.shield",@"checkAllSaves",NO,^{ [owner checkSaves:NO]; });
}
- (UIButton *)recentSavesButton {
    if (!SinnerSaveLibrary.current.recentSlots.count) return nil;
    __weak typeof(self) owner=self;
    return SinnerAction(@"Recent Quick Saves",@"clock",@"recentQuickSaves",NO,^{
        [owner showPanel:@"Recent Quick Saves" content:^(FaythOptions *page) {
            page.reloadOnReturn=YES;
            NSArray *recent=SinnerSaveLibrary.current.recentSlots;
            __weak FaythOptions *list=page;
            if (!recent.count) [page note:@"No recent quick saves are available." in:page.body];
            for (NSDictionary *item in recent) {
                NSString *key=[@"recent-slot-" stringByAppendingString:[item[@"slot"] stringValue]];
                UIButton *row=SinnerAction(item[@"title"],@"clock",key,NO,^{
                    [list slotAction:4 item:item];
                });
                NSString *detail=[item[@"name"] length] ? when(item[@"date"]) : bytes([item[@"info"] fileSize]);
                subtitle(row,[item[@"locked"] boolValue] ? [detail stringByAppendingString:@"  ·  Locked"] : detail);
                showPreview(row,item);
                [page.body addArrangedSubview:row];
            }
            [page.body addArrangedSubview:SinnerAction(@"All Quick Saves",@"list.bullet",@"allQuickSaves",NO,^{
                [list open:6];
            })];
        }];
    });
}
- (UIButton *)latestButton {
    NSDictionary *item=[SinnerSaveLibrary.current slots:SinnerNewest].firstObject;
    if (!item) return nil;
    __weak typeof(self) owner=self;
    UIButton *latest=SinnerAction(@"Continue Latest Quick Save",@"clock.fill",@"continueLatest",NO,^{
        [owner checkSaves:YES];
    });
    subtitle(latest,[item[@"sizeOK"] boolValue]?item[@"title"]:@"Newest file needs review  ·  Check for an earlier save");
    return latest;
}
- (void)copySlot:(NSDictionary *)item {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    BOOL recovery=item[@"archive"]!=nil;
    [self storage:recovery?@"Restoring a copy…":@"Copying quick save…" work:^NSString *(NSError **error){
        if (!checkedSave(lib,item,error)) return nil;
        NSNumber *n=[lib duplicate:item error:error];
        return n?[NSString stringWithFormat:@"Saved to slot #%@. The original is unchanged.",n]:nil;
    } finished:^(NSString *ok,NSString *failure){
        [self returnWithTitle:ok?(recovery?@"Restored":@"Duplicated"):@"Could not copy" message:ok?:failure];
    }];
}
- (void)verifySlot:(NSDictionary *)item {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    [self storage:@"Checking quick save…" work:^NSString *(NSError **error){
        return checkedSave(lib,item,error);
    } finished:^(NSString *ok,NSString *failure){
        [self notice:ok?@"Check passed":@"Check failed" message:ok?:failure];
    }];
}
- (void)editSlot:(NSDictionary *)item name:(NSString *)name favorite:(BOOL)favorite locked:(BOOL)locked {
    NSError *error=nil;
    BOOL ok=[SinnerSaveLibrary.current edit:item name:name favorite:favorite locked:locked error:&error];
    [self returnWithTitle:@"Could not update" message:ok?nil:error.localizedDescription];
}
- (void)renameSlot:(NSDictionary *)item {
    __weak typeof(self) owner=self;
    void (^rename)(NSString *)=^(NSString *name){
        [owner editSlot:item name:name favorite:[item[@"favorite"] boolValue] locked:[item[@"locked"] boolValue]];
    };
    [self showPanel:@"Label Quick Save" content:^(FaythOptions *page){
        __weak FaythOptions *picker=page;
        UIStackView *s=[page card:item[@"title"]];
        [s addArrangedSubview:SinnerAction(@"Type a Label",@"keyboard",@"customLabel",YES,^{
            UIAlertController *alert=[UIAlertController alertControllerWithTitle:@"Label Quick Save"
                message:@"Up to 48 characters. Leave blank to show the date." preferredStyle:UIAlertControllerStyleAlert];
            [alert addTextFieldWithConfigurationHandler:^(UITextField *field){
                field.text=item[@"name"]; field.placeholder=@"Label"; field.clearButtonMode=UITextFieldViewModeAlways;
            }];
            UITextField *field=alert.textFields.firstObject;
            [alert addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
            [alert addAction:[UIAlertAction actionWithTitle:@"Save" style:UIAlertActionStyleDefault
                handler:^(UIAlertAction *a){ rename(field.text); }]];
            [picker presentViewController:alert animated:YES completion:nil];
        })];
        [page note:@"Or pick a label with your controller." in:s];
        for (NSString *text in @[@"Before boss",@"Exploring",@"Story",@"Blitzball",@"Side quests",@"Backup"]) {
            [s addArrangedSubview:SinnerAction(text,@"tag",nil,NO,^{ rename(text); })];
        }
        if ([item[@"name"] length]) [s addArrangedSubview:SinnerAction(@"Clear Label",@"xmark",@"clearLabel",NO,^{rename(@"");})];
    }];
}
- (void)manage:(NSDictionary *)item {
    __weak typeof(self) owner=self;
    [self showPanel:@"Manage Quick Save" content:^(FaythOptions *page){
        BOOL locked=[item[@"locked"] boolValue],favorite=[item[@"favorite"] boolValue],valid=[item[@"sizeOK"] boolValue];
        UIStackView *s=[page card:item[@"title"]];
        [page note:[NSString stringWithFormat:@"%@  ·  %@",when(item[@"date"]),bytes([item[@"info"] fileSize])] in:s];
        UIButton *load=SinnerAction(@"Load",@"clock.arrow.circlepath",@"loadSlot",YES,^{ [owner slotAction:4 item:item]; });
        load.enabled=valid;
        showPreview(load,item);
        [s addArrangedSubview:load];
        if (!valid) [page note:@"This file has an unexpected size. Try another save." in:s];
        [s addArrangedSubview:SinnerAction(@"Edit Label",@"tag",@"labelSlot",NO,^{ [owner renameSlot:item]; })];
        [s addArrangedSubview:SinnerAction(favorite?@"Remove from Favorites":@"Add to Favorites",favorite?@"star.fill":@"star",@"favoriteSlot",NO,^{
            [owner editSlot:item name:item[@"name"] favorite:!favorite locked:locked];
        })];
        [s addArrangedSubview:SinnerAction(locked?@"Unlock Quick Save":@"Lock Quick Save",locked?@"lock.open":@"lock",@"lockSlot",NO,^{
            [owner editSlot:item name:item[@"name"] favorite:favorite locked:!locked];
        })];
        [s addArrangedSubview:SinnerAction(@"Check File",@"checkmark.shield",@"verifySlot",NO,^{ [owner verifySlot:item]; })];
        UIButton *copy=SinnerAction(@"Duplicate to New Slot",@"plus.square.on.square",@"copySlot",NO,^{ [owner copySlot:item]; });
        copy.enabled=valid;
        [s addArrangedSubview:copy];
        __weak FaythOptions *review=page;
        UIButton *export=SinnerAction(@"Export to Files",@"square.and.arrow.up",@"exportSlot",NO,^{
            [review exportItem:item card:NO];
        });
        export.enabled=valid;
        [s addArrangedSubview:export];
        [page note:@"Export writes the quick save only. Its label, favorite, lock and preview stay here." in:s];
        if (locked) [page note:@"Unlock to replace or remove this slot in Glass. You can still load or duplicate it." in:s];
        if (owner.mode==2) {
            UIButton *replace=SinnerAction(@"Replace with Current Game",@"square.and.arrow.down",@"replaceSlot",NO,^{ [owner slotAction:5 item:item]; });
            replace.enabled=!locked; [s addArrangedSubview:replace];
        }
        UIButton *remove=SinnerAction(@"Move to Recovery",@"trash",@"deleteSlot",NO,^{ [owner slotAction:0 item:item]; });
        remove.enabled=!locked; remove.tintColor=UIColor.systemOrangeColor;
        [s addArrangedSubview:remove];
    }];
}

- (void)reviewRecovery:(NSDictionary *)item {
    __weak typeof(self) owner=self;
    [owner showPanel:@"Recovery Copy" content:^(FaythOptions *page){
        UIStackView *detail=[page card:item[@"title"]];
        [page note:when(item[@"date"]) in:detail];
        [detail addArrangedSubview:SinnerAction(@"Restore to New Slot",@"plus.square.on.square",@"recoverSlot",YES,^{
            [owner copySlot:item];
        })];
        [detail addArrangedSubview:SinnerAction(@"Check File & Checksum",@"checkmark.shield",@"verifyRecovery",NO,^{
            [owner verifySlot:item];
        })];
        UIButton *discard=SinnerAction(@"Delete Permanently",@"trash",@"discardSlot",NO,^{
            [owner confirm:@"Delete recovery copy?" message:@"This cannot be undone. Active quick saves and memory card saves will stay unchanged."
                action:@"Delete Permanently" perform:^{
                    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
                    [owner storage:@"Checking recovery copy…" work:^NSString *(NSError **error){
                        return [lib discard:item error:error]?@"":nil;
                    } finished:^(NSString *ok,NSString *failure){
                        [owner returnWithTitle:@"Could not delete" message:failure];
                    }];
                }];
        });
        discard.tintColor=UIColor.systemRedColor;
        [detail addArrangedSubview:discard];
    }];
}
- (void)renderRecovery {
    __weak typeof(self) owner=self;
    NSArray *items=SinnerSaveLibrary.current.recovered;
    UIStackView *s=[self card:@"Recovery"];
    [self note:@"Recovering a save creates a new numbered slot and keeps this copy. Deleting a recovery copy is permanent." in:s];
    if (!items.count) [self note:@"No quick saves in Recovery." in:s];
    NSUInteger end=MIN(self.limit,items.count);
    for (NSUInteger i=0;i<end;i++) {
        NSDictionary *item=items[i];
        UIButton *review=SinnerAction(item[@"title"],@"arrow.counterclockwise",
                                       [@"archive-" stringByAppendingString:item[@"archive"]],NO,^{
            [owner reviewRecovery:item];
        });
        subtitle(review,[NSString stringWithFormat:@"%@  ·  %@",when(item[@"date"]),bytes([item[@"info"] fileSize])]);
        showPreview(review,item);
        [s addArrangedSubview:review];
    }
    if (end<items.count) [s addArrangedSubview:SinnerAction(@"Show More",@"chevron.down",@"moreRecovery",NO,^{
        owner.limit+=20; [owner render];
    })];
}
- (void)renderSaves {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    NSArray *slots=[lib slots:self.saveOrder];
    NSArray *recovered=lib.recovered;
    unsigned long long total=0,archived=0;
    for (NSDictionary *item in slots) total+=[item[@"info"] fileSize];
    for (NSDictionary *item in recovered) archived+=[item[@"info"] fileSize];
    __weak typeof(self) owner=self;
    UIStackView *s=[self card:@"Quick saves"];
    [self note:@"Choose a save to load it. Use ••• to label, protect, copy or remove a save." in:s];
    UISegmentedControl *order=[[UISegmentedControl alloc] initWithItems:@[@"Newest",@"Oldest",@"Slot",@"Favorites"]];
    order.accessibilityIdentifier=@"saveOrder"; order.accessibilityLabel=@"Show quick saves";
    order.selectedSegmentIndex=self.saveOrder;
    [order.heightAnchor constraintGreaterThanOrEqualToConstant:42].active=YES;
    [order addAction:[UIAction actionWithHandler:^(UIAction *a){
        owner.saveOrder=[(UISegmentedControl *)a.sender selectedSegmentIndex];
        owner.limit=20;
        [owner render];
    }] forControlEvents:UIControlEventValueChanged];
    [s addArrangedSubview:order];
    UIButton *history=SinnerAction(@"Recovery",@"arrow.counterclockwise",@"recovery",NO,^{
        [owner showPanel:@"Quick Save Recovery" content:^(FaythOptions *page){ [page renderRecovery]; }];
    });
    if (recovered.count) subtitle(history,[NSString stringWithFormat:@"%lu saved  ·  %@",(unsigned long)recovered.count,bytes(archived)]);
    else subtitle(history,@"No recovery copies yet");
    [s addArrangedSubview:history];
    [s addArrangedSubview:[self checkButton]];
    [s addArrangedSubview:[self exportButton]];
    [s addArrangedSubview:SinnerAction(@"Import Quick Saves",@"square.and.arrow.down",@"importSlot",NO,^{
        [owner importFile:NO];
    })];
    [self note:@"Only import your own trusted English PAL .ffxsnap files. Each gets a new slot." in:s];
    if (!slots.count) [self note:self.saveOrder==SinnerFavorites?@"No favorites yet. Add one with •••.":@"Pause during play and choose Quick Save to create your first save." in:s];
    else [self note:[NSString stringWithFormat:@"%lu %@  ·  %@",(unsigned long)slots.count,slots.count==1?@"save":@"saves",bytes(total)] in:s];
    NSUInteger end=MIN(self.limit,slots.count);
    for (NSUInteger i=0;i<end;i++) {
        NSDictionary *item=slots[i];
        BOOL valid=[item[@"sizeOK"] boolValue];
        UIButton *pick=SinnerAction(item[@"title"],valid?@"clock":@"exclamationmark.triangle",
            [@"slot-" stringByAppendingString:[item[@"slot"] stringValue]],NO,^{
                if (valid) [owner slotAction:4 item:item]; else [owner manage:item];
            });
        NSString *prefix=(!i && self.saveOrder==SinnerNewest)?@"Latest  ·  ":@"";
        NSString *detail=[item[@"name"] length]?[when(item[@"date"]) stringByAppendingString:@"  ·  "]:@"";
        subtitle(pick,valid?[NSString stringWithFormat:@"%@%@%@",prefix,detail,bytes([item[@"info"] fileSize])]:
                           @"Unexpected size  ·  Review file");
        showPreview(pick,item);
        UIButton *more=SinnerAction(nil,@"ellipsis",[@"manage-" stringByAppendingString:[item[@"slot"] stringValue]],NO,^{ [owner manage:item]; });
        more.accessibilityLabel=[@"Manage " stringByAppendingString:item[@"title"]];
        [more.widthAnchor constraintEqualToConstant:54].active=YES;
        [s addArrangedSubview:SinnerPair(pick,more)];
    }
    if (end<slots.count) [s addArrangedSubview:SinnerAction(@"Show More Saves",@"chevron.down",@"olderSaves",NO,^{
        owner.limit+=20;
        owner.focus.identifier=[@"slot-" stringByAppendingString:[slots[end][@"slot"] stringValue]];
        [owner render];
    })];
    NSFileManager *fm=NSFileManager.defaultManager;
    UIStackView *imports=nil;
    for (NSString *file in [fm contentsOfDirectoryAtPath:lib.directory error:NULL]) {
        if (![file.pathExtension.lowercaseString isEqual:@"p2s"]) continue;
        NSString *path=[lib.directory stringByAppendingPathComponent:file];
        NSDictionary *info=[fm attributesOfItemAtPath:path error:NULL];
        if (![info.fileType isEqual:NSFileTypeRegular] || !info.fileModificationDate) continue;
        if (!imports) {
            imports=[self card:@"PCSX2 states"];
            [self note:@"OpenFayth imports French PAL SCES-50491 states only. Use trusted files from your own game." in:imports];
        }
        NSDictionary *item=@{@"date":info.fileModificationDate,@"path":path,@"info":info,@"title":file};
        UIButton *pick=SinnerAction(file,@"doc",nil,NO,^{ [owner slotAction:8 item:item]; });
        pick.enabled=((self.packs>>8)&7)==1;
        [imports addArrangedSubview:pick];
    }
}

#pragma mark - Memory card
- (void)autoBackupIfNeeded {
    if (![self.values[@"autoCardBackup"] boolValue]) return;
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    if (![lib.cardSummary[@"slots"] unsignedIntegerValue]) return;
    [self storage:@"Checking memory card…" work:^NSString *(NSError **error){
        return [lib backupCard:YES error:error];
    } finished:^(NSString *ok,NSString *failure){
        if (!ok) {
            self.backupWarning=@"Automatic backup failed. Check Memory Card & Backups before continuing.";
            [self render];
        }
    }];
}
- (void)cardAction:(NSDictionary *)item operation:(NSString *)op {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    BOOL restore=[op isEqual:@"restore"],discard=[op isEqual:@"discard"];
    if (restore && self.mode!=1) return;
    NSString *title=restore?@"Restoring memory card…":discard?@"Checking backup…":@"Verifying backup…";
    [self storage:title work:^NSString *(NSError **error){
        if (restore) return [lib restoreCard:item error:error];
        if (discard) return [lib discardCard:item error:error]?@"":nil;
        return [lib verifyCard:item error:error]?@"":nil;
    } finished:^(NSString *ok,NSString *failure){
        if (!ok) [self returnWithTitle:@"Backup unavailable" message:failure];
        else if (restore) {
            NSString *kept=ok.length?[NSString stringWithFormat:@"The previous folder was kept in Files → Card Backups → %@.",ok]:@"There were no previous card files.";
            [self returnWithTitle:@"Memory card restored" message:[@"Choose Play and load at the title screen. Quick saves are unchanged.\n\n" stringByAppendingString:kept]];
        } else if (discard) [self returnWithTitle:nil message:nil];
        else [self notice:@"Backup checked" message:[item[@"legacy"] boolValue]?
            @"The slot layout and file sizes match English PAL. This older copy has no checksums.":
            @"All English PAL slot files match the checksums from when this backup was made."];
    }];
}
- (void)selectCardSlot:(NSDictionary *)item {
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    __weak typeof(self) owner=self;
    __block NSArray *slots;
    [self storage:@"Comparing memory cards…" work:^NSString *(NSError **error){
        slots=[lib slotsInBackup:item error:error];
        return slots?@"":nil;
    } finished:^(NSString *ok,NSString *failure){
        if (!ok) { [owner notice:@"Could not compare slots" message:failure]; return; }
        [owner showPanel:@"Restore One Slot" content:^(FaythOptions *page){
            UIStackView *s=[page card:when(item[@"date"])];
            [page note:@"Choose a slot to add or replace at its original number. Other slots keep their current saves. An identical slot needs no recovery." in:s];
            if (owner.mode!=1) [page note:@"You can compare now. To restore, reopen Sinner before Play." in:s];
            if ([item[@"legacy"] boolValue]) [page note:@"Older backup without checksums. Only the layout and sizes could be checked." in:s];
            BOOL available=NO;
            for (NSDictionary *choice in slots) {
                NSNumber *number=choice[@"number"];
                NSString *state=choice[@"state"];
                BOOL same=[state isEqual:@"Identical"];
                NSString *title=[NSString stringWithFormat:@"Slot %@  ·  %@",number,state];
                UIButton *button=SinnerAction(title,same?@"checkmark.circle":@"arrow.counterclockwise",
                    [NSString stringWithFormat:@"restoreCardSlot-%@",number],NO,^{
                    if (owner.mode!=1 || same) return;
                    NSString *prompt=[NSString stringWithFormat:@"%@ slot %@ from this backup? Sinner will keep the full previous card in Card Backups. All other slots stay as they are.%@",state,number,
                         [item[@"legacy"] boolValue]?@"\n\nThis older backup has no checksums.":@""];
                    [owner confirm:@"Restore one slot?" message:prompt action:@"Restore Slot" perform:^{
                        if (owner.mode!=1) return;
                        [owner storage:@"Restoring one slot…" work:^NSString *(NSError **error){
                            return [lib restoreCard:item selecting:choice error:error];
                        } finished:^(NSString *prior,NSString *failure){
                            if (!prior) { [owner returnWithTitle:@"Could not restore" message:failure]; return; }
                            NSString *kept=prior.length?[NSString stringWithFormat:@"\n\nPrevious card in Files → Card Backups → %@.",prior]:@"";
                            [owner returnWithTitle:@"Slot restored" message:[NSString stringWithFormat:@"Slot %@ is ready. Choose Play and load at the title screen.%@",number,kept]];
                        }];
                    }];
                });
                button.enabled=!same && owner.mode==1;
                available|=button.enabled;
                [s addArrangedSubview:button];
            }
            if (!available && owner.mode==1) [page note:@"All the slots in this backup are already on your card." in:s];
        }];
    }];
}
- (void)reviewCard:(NSDictionary *)item {
    __weak typeof(self) owner=self;
    [self showPanel:@"Card Backup" content:^(FaythOptions *page){
        UIStackView *s=[page card:when(item[@"date"])];
        BOOL legacy=[item[@"legacy"] boolValue];
        [page note:[NSString stringWithFormat:@"%@  ·  %@ card slots\n%@",item[@"kind"],item[@"slots"],item[@"name"]] in:s];
        if (legacy) [page note:@"Older backup without checksums. Sinner can only verify its structure and sizes." in:s];
        [s addArrangedSubview:SinnerAction(@"Verify Backup",@"checkmark.shield",@"verifyBackup",YES,^{
            [owner cardAction:item operation:@"verify"];
        })];
        __weak FaythOptions *review=page;
        [s addArrangedSubview:SinnerAction(@"Export Backup to Files",@"square.and.arrow.up",@"exportCard",NO,^{
            [review exportItem:item card:YES];
        })];
        [s addArrangedSubview:SinnerAction(@"Compare & Restore One Slot",@"square.on.square",@"compareSlots",NO,^{
            [owner selectCardSlot:item];
        })];
        UIButton *restore=SinnerAction(@"Restore Memory Card",@"arrow.counterclockwise",@"restoreBackup",NO,^{
            NSString *prompt=[NSString stringWithFormat:@"Replace the entire card with %@? Sinner will keep the current folder in Card Backups. Quick saves stay unchanged.%@",
                              when(item[@"date"]),legacy?@"\n\nThis older backup has no checksums.":@""];
            [owner confirm:@"Restore memory card?" message:prompt action:@"Restore Card" perform:^{
                [owner cardAction:item operation:@"restore"];
            }];
        });
        restore.enabled=owner.mode==1;
        [s addArrangedSubview:restore];
        if (!restore.enabled) [page note:@"To restore a card, finish saving and reopen Sinner. Choose Memory Card & Backups before Play." in:s];
        if (!legacy) {
            UIButton *discard=SinnerAction(@"Delete Backup",@"trash",@"discardBackup",NO,^{
                [owner confirm:@"Delete this backup?" message:[NSString stringWithFormat:@"%@\n\nThis cannot be undone. Your current memory card stays unchanged.",item[@"name"]]
                    action:@"Delete Backup" perform:^{ [owner cardAction:item operation:@"discard"]; }];
            });
            discard.tintColor=UIColor.systemRedColor;
            [s addArrangedSubview:discard];
        }
    }];
}
static NSString *folderTitle(NSString *name) {
    return name.length ? [@"Save Folders / " stringByAppendingString:name] : @"Original folder";
}
- (void)openFolders {
    [self showPanel:@"Save Folder" content:^(FaythOptions *page) {
        page.reloadOnReturn=YES;
        SinnerSaveFolders *folders=SinnerSaveFolders.current;
        __weak FaythOptions *owner=page;
        UIStackView *box=[page card:@"Next launch"];
        [page note:[NSString stringWithFormat:@"Playing in %@. Each folder has separate quick saves, a memory card and backups. Changing folders leaves every file in place.",folderTitle(folders.active)] in:box];
        NSArray *options=folders.choices;
        for (NSString *name in options) {
            BOOL chosen=[name isEqual:folders.selected];
            NSString *title=folderTitle(name);
            UIButton *row=SinnerAction(title,chosen?@"checkmark.circle.fill":@"folder",nil,NO,^{
                NSString *message=[NSString stringWithFormat:@"Sinner will open %@ the next time you launch it. Until then, your current saves and card stay active.",title];
                [owner confirm:@"Change Save Folder?" message:message action:@"Use on Next Launch" perform:^{
                    if ([folders select:name]) [owner returnWithTitle:nil message:nil];
                    else [owner returnWithTitle:@"Folder unavailable" message:@"Check this folder in Files."];
                }];
            });
            row.enabled=!chosen;
            if (chosen) subtitle(row,@"Selected for next launch");
            [box addArrangedSubview:row];
        }
        [box addArrangedSubview:SinnerAction(@"New Playthrough Folder",@"folder.badge.plus",@"newSaveFolder",NO,^{
            [owner confirm:@"Create Save Folder?" message:@"Start with a separate empty card and quick save list on the next launch. Existing progress stays in the current folder." action:@"Create Folder" perform:^{
                NSString *name=[folders create];
                if (name && [folders select:name]) [owner returnWithTitle:nil message:nil];
                else [owner returnWithTitle:@"Could not create folder" message:@"Check storage and the Save Folders directory in Files."];
            }];
        })];
        [page note:@"New folders appear in Files → Sinner → Save Folders. Choose the original folder to return to older saves. Only rename inactive folders while Sinner is closed." in:box];
    }];
}
- (void)renderCard {
    __weak typeof(self) owner=self;
    SinnerSaveLibrary *lib=SinnerSaveLibrary.current;
    NSDictionary *summary=lib.cardSummary;
    NSArray *items=lib.cardBackups;
    SinnerSaveFolders *folders=SinnerSaveFolders.current;
    if (folders) {
        self.reloadOnReturn=YES;
        UIButton *folder=SinnerAction(@"Save Folder",@"folder",@"saveFolder",NO,^{ [owner openFolders]; });
        NSString *title=folderTitle(folders.active);
        if (![folders.active isEqual:folders.selected])
            title=[title stringByAppendingFormat:@"  ·  Next launch · %@",folderTitle(folders.selected)];
        subtitle(folder,title);
        [self.body addArrangedSubview:folder];
    }
    UIStackView *s=[self card:@"Memory card"];
    if ([summary[@"slots"] unsignedIntegerValue]) {
        [self note:[NSString stringWithFormat:@"%@ English PAL slots  ·  Last saved %@",summary[@"slots"],when(summary[@"date"])] in:s];
    } else [self note:@"No complete English PAL saves found. Save at a sphere to create one." in:s];
    [s addArrangedSubview:SinnerAction(@"Back Up Memory Card",@"externaldrive.badge.plus",@"makeBackup",YES,^{
        [owner storage:@"Backing up memory card…" work:^NSString *(NSError **error){
            return [lib backupCard:NO error:error];
        } finished:^(NSString *ok,NSString *failure){
            [owner returnWithTitle:ok?@"Backup verified":@"Could not back up"
                           message:ok?[NSString stringWithFormat:@"Saved in the current folder under Card Backups → %@.",ok]:failure];
        }];
    })];
    [self toggle:@"autoCardBackup" title:@"Automatic backups" in:s];
    [self note:@"After you apply this setting, Sinner checks for changes at launch and when you pause with an idle card. It keeps the latest three automatic copies. Manual copies stay until you delete them." in:s];
    [s addArrangedSubview:[self checkButton]];
    [s addArrangedSubview:[self exportButton]];
    s=[self card:@"Card Backups"];
    [s addArrangedSubview:SinnerAction(@"Import Card Backup",@"square.and.arrow.down",@"importCard",NO,^{
        [owner importFile:YES];
    })];
    [self note:@"Open a backup to export a .sinnercard file. Choose a folder outside Sinner before reinstalling. Importing adds a backup without replacing the active card." in:s];
    if (!items.count) [self note:@"No backups yet." in:s];
    NSUInteger end=MIN(self.limit,items.count);
    for (NSUInteger i=0;i<end;i++) {
        NSDictionary *item=items[i];
        NSString *kind=item[@"kind"];
        UIButton *review=SinnerAction(when(item[@"date"]),@"externaldrive",
            [@"card-" stringByAppendingString:item[@"name"]],NO,^{ [owner reviewCard:item]; });
        subtitle(review,kind.length?[NSString stringWithFormat:@"%@  ·  %@ slots",kind,item[@"slots"]]:@"Unrecognized folder  ·  Check in Files");
        review.enabled=kind.length>0;
        [s addArrangedSubview:review];
    }
    if (end<items.count) [s addArrangedSubview:SinnerAction(@"Show More",@"chevron.down",@"moreCards",NO,^{
        owner.limit+=20; [owner render];
    })];
}
- (void)openCard {
    [self showPanel:@"Memory Card & Backups" content:^(FaythOptions *page){ [page renderCard]; }];
}
@end
