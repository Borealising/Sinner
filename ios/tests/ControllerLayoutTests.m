#import "ControllerLayout.h"

int main(void) {
    @autoreleasepool {
        NSMutableDictionary *draft=SinnerControllerDefaults().mutableCopy;
        SinnerController standard=SinnerLayout(draft);
        assert(standard.deadZone==4000 && standard.trigger==8192 && !standard.eastConfirm);
        assert(standard.pauseOnDisconnect && standard.vibration==0 && standard.prompts==SinnerAutomatic);
        assert(SinnerDetectPad(5,nil,nil)==SinnerSwitch);
        assert(SinnerDetectPad(13,@"Gamepad",nil)==SinnerSwitch);
        assert(SinnerDetectPad(6,@"Nintendo Switch Pro Controller",nil)==SinnerSwitch);
        assert(SinnerDetectPad(0,@"MFi",@"b.circle.fill")==SinnerSwitch);
        assert(SinnerDetectPad(2,@"Gamepad",nil)==SinnerXbox);
        assert(SinnerDetectPad(0,nil,@"a.circle")==SinnerXbox);
        assert(SinnerDetectPad(7,@"DualSense",nil)==SinnerPlayStation);
        assert(SinnerDetectPad(0,nil,nil)==SinnerPlayStation);
        SinnerController automatic=SinnerResolveLayout(standard,YES,SinnerSwitch);
        assert([SinnerLegend(automatic,NO) containsString:@"B Choose    A Back"]);
        assert(SinnerPromptKey(automatic)==0x98765432102ull);
        automatic.eastConfirm=YES;
        assert(SinnerPromptKey(automatic)==0x98765432102ull);
        assert(SinnerAssign(draft,SinnerAssignmentKey(8),@7));
        SinnerController changed=SinnerResolveLayout(SinnerLayout(draft),YES,SinnerSwitch);
        assert(SinnerPromptKey(changed)==0x97865432102ull);
        assert([SinnerPhysicalNames(changed.prompts)[SinnerSourceButton(changed,8)] isEqual:@"A"]);
        SinnerController disconnected=SinnerResolveLayout(changed,NO,SinnerSwitch);
        assert(disconnected.prompts==SinnerPlayStation && SinnerSourceButton(disconnected,8)==8);
        assert(SinnerResolveLayout(changed,YES,SinnerXbox).prompts==SinnerSwitch);
        assert(SinnerResolveLayout(standard,YES,SinnerXbox).prompts==SinnerXbox);
        draft=SinnerControllerDefaults().mutableCopy;
        for (NSNumber *level in @[@0,@25,@50,@75,@100]) {
            assert(SinnerLayout(@{@"padVibration":level}).vibration==level.unsignedCharValue);
        }
        for (id value in @[@-1,@255,@"50",NSNull.null]) {
            assert(SinnerLayout(@{@"padVibration":value}).vibration==0);
        }
        assert([SinnerLegend(standard,NO) containsString:@"× Choose"]);
        draft[@"padPrompts"]=@1;
        draft[@"mod_speed"]=@400;
        assert([SinnerLegend(SinnerLayout(draft),NO) containsString:@"B Choose    A Back"]);
        assert([SinnerLegend(SinnerLayout(draft),YES) containsString:@"X Done"]);
        draft[@"padMenuEast"]=@1;
        assert([SinnerLegend(SinnerLayout(draft),NO) containsString:@"A Choose    B Back"]);
        NSDictionary *saved=SinnerLayoutSnapshot(draft);
        assert(saved && !saved[@"mod_speed"] && saved.count==SinnerControllerDefaults().count);
        draft[@"padPrompts"]=@2;
        assert([SinnerLegend(SinnerLayout(draft),YES) containsString:@"B Toggle    Y Done    A Cancel"]);
        assert([SinnerPhysicalNames(1)[4] isEqual:@"L"] && [SinnerPhysicalNames(2)[2] isEqual:@"LT"]);
        draft[@"padPrompts"]=@7;
        assert(!SinnerLayoutSnapshot(draft) && !SinnerLayoutSnapshot(@{}));
        draft[@"padPrompts"]=@2;
        draft[@"padTo0"]=@1;
        assert(!SinnerLayoutSnapshot(draft));
        [draft setDictionary:SinnerControllerDefaults()];
        for (int v=INT16_MIN;v<=INT16_MAX;v++) {
            assert(SinnerAxis(&standard,(int16_t)v)==(abs(v)<4000?128:((v+32768)>>8)));
        }
        for (unsigned mask=0;mask<=UINT16_MAX;mask++) {
            assert(SinnerGameButtons(&standard,mask)==(mask&~1u));
            assert(SinnerMenuButtons(&standard,mask)==mask);
        }
        for (NSUInteger i=0;i<10;i++) {
            for (NSUInteger j=0;j<10;j++) {
                [draft setDictionary:SinnerControllerDefaults()];
                assert(SinnerAssign(draft,SinnerAssignmentKey(i),@(j)));
                SinnerController test=SinnerLayout(draft);
                assert(SinnerGameButtons(&test,SinnerButtonBit(i))==SinnerButtonBit(j));
                assert(SinnerGameButtons(&test,SinnerButtonBit(j))==SinnerButtonBit(i));
                assert(SinnerGameButtons(&test,0xffff)==0xfffe);
                assert(SinnerGameButtons(&test,0x00f9)==0x00f8);
                assert(SinnerMenuButtons(&test,SinnerButtonBit(i))==SinnerButtonBit(i));
            }
        }
        assert(!SinnerAssign(draft,@"padMenuEast",@7));
        assert(!SinnerAssign(draft,SinnerAssignmentKey(0),@12));
        draft[@"padTo8"]=@7; // duplicate, must reject the whole assignment table
        draft[@"padDeadZone"]=@"12";
        draft[@"padTrigger"]=@99;
        draft[@"padMenuEast"]=@1;
        SinnerController east=SinnerLayout(draft);
        assert(SinnerGameButtons(&east,0x4000)==0x4000);
        assert(SinnerMenuButtons(&east,0x4001)==0x2001);
        assert(SinnerMenuButtons(&east,0x2001)==0x4001);
        assert(east.deadZone==4000 && east.trigger==8192);
        draft[@"padDeadZone"]=@18;
        draft[@"padResponse"]=@1;
        draft[@"padTrigger"]=@75;
        draft[@"padSwapSticks"]=@1;
        draft[@"padInvertLeftY"]=@1;
        draft[@"padInvertRightY"]=@1;
        SinnerController custom=SinnerLayout(draft);
        assert(SinnerAxis(&custom,5100)==128 && custom.trigger==24576);
        assert(SinnerAxis(&custom,16384)<SinnerAxis(&standard,16384));
        uint8_t sample[4]={78,255,201,128};
        SinnerSticks(&custom,sample);
        assert(sample[0]==201 && sample[1]==128 && sample[2]==78 && sample[3]==0);
        for (int i=0;i<3;i++) {
            draft[@"padResponse"]=@(i);
            SinnerController test=SinnerLayout(draft);
            int last=0;
            for (int v=INT16_MIN;v<=INT16_MAX;v++) {
                int current=SinnerAxis(&test,(int16_t)v);
                assert(current>=last);
                last=current;
            }
            assert(SinnerAxis(&test,INT16_MIN)==0 && SinnerAxis(&test,0)==128 && last==255);
        }
        puts("Controller mapping and response tests passed");
    }
    return 0;
}
