#import "GlassFocus.h"

static void collectControls(UIView *view, NSMutableArray<UIControl *> *items) {
    if (view.hidden || !view.userInteractionEnabled) return;
    if ([view isKindOfClass:UIControl.class]) {
        UIControl *control=(UIControl *)view;
        if (control.enabled) [items addObject:control];
    } else if ([view isKindOfClass:UIVisualEffectView.class]) {
        collectControls(((UIVisualEffectView *)view).contentView,items);
    } else if ([view isKindOfClass:UIStackView.class]) {
        for (UIView *child in ((UIStackView *)view).arrangedSubviews) collectControls(child,items);
    } else {
        for (UIView *child in view.subviews) collectControls(child,items);
    }
}

@implementation GlassFocus {
    __weak UIScrollView *_scroll;
    __weak UIStackView *_body;
    UIView *_outline;
    NSInteger _index;
    NSMapTable<UIButton *,void (^)(NSInteger)> *_handlers;
}
- (instancetype)initWithScroll:(UIScrollView *)scroll body:(UIStackView *)body {
    if (!(self=[super init])) return nil;
    _scroll=scroll; _body=body;
    _handlers=[NSMapTable weakToStrongObjectsMapTable];
    _outline=[UIView new];
    _outline.userInteractionEnabled=NO;
    _outline.hidden=YES;
    _outline.layer.borderWidth=3;
    _outline.layer.borderColor=[UIColor colorWithRed:.35 green:.92 blue:.84 alpha:1].CGColor;
    _outline.layer.cornerCurve=kCACornerCurveContinuous;
    _outline.accessibilityIdentifier=@"controllerFocus";
    [scroll addSubview:_outline];
    return self;
}
- (void)bind:(UIButton *)button action:(void (^)(NSInteger))handler {
    [_handlers setObject:[handler copy] forKey:button];
}
- (void)beginRebuild {
    [_handlers removeAllObjects];
}
- (NSArray<UIControl *> *)targets {
    NSMutableArray<UIControl *> *items=[NSMutableArray array];
    collectControls(_body,items);
    if (self.identifier) {
        for (NSUInteger i=0;i<items.count;i++) {
            if ([items[i].accessibilityIdentifier isEqual:self.identifier]) { _index=i; break; }
        }
    }
    _index=MAX(0,MIN(_index,(NSInteger)items.count-1));
    return items;
}
- (void)draw:(UIControl *)item scroll:(BOOL)move {
    self.identifier=item.accessibilityIdentifier;
    CGRect rect=[item convertRect:item.bounds toView:_scroll];
    _outline.frame=CGRectInset(rect,-5,-5);
    _outline.layer.cornerRadius=MIN(28,CGRectGetHeight(_outline.bounds)/2);
    _outline.hidden=CGRectIsEmpty(rect);
    [_scroll bringSubviewToFront:_outline];
    if (move) [_scroll scrollRectToVisible:CGRectInset(rect,0,-14) animated:NO];
}
- (void)refresh:(BOOL)visible {
    if (!visible) { _outline.hidden=YES; return; }
    NSArray *items=[self targets];
    if (items.count) [self draw:items[_index] scroll:NO];
    else _outline.hidden=YES;
}
- (void)handle:(SinnerPad)command {
    NSArray<UIControl *> *items=[self targets];
    if (!items.count) return;
    UIControl *item=items[_index];
    NSInteger delta=(command & PadLeft)?-1:(command & PadRight)?1:0;
    BOOL choose=(command & PadCross)!=0;
    NSInteger step=(command & PadUp)?-1:(command & PadDown)?1:(command & PadL1)?-5:(command & PadR1)?5:0;
    if (step) {
        _index=MAX(0,MIN((NSInteger)items.count-1,_index+step));
        [self draw:items[_index] scroll:YES];
        return;
    }
    if (!delta && !choose) return;
    [self draw:item scroll:YES];
    if ([item isKindOfClass:UISwitch.class]) {
        UISwitch *toggle=(UISwitch *)item;
        BOOL next=choose?!toggle.on:delta>0;
        if (next!=toggle.on) {
            toggle.on=next;
            [toggle sendActionsForControlEvents:UIControlEventValueChanged];
        }
    } else if ([item isKindOfClass:UISegmentedControl.class]) {
        UISegmentedControl *segments=(UISegmentedControl *)item;
        NSInteger count=segments.numberOfSegments;
        if (!count) return;
        NSInteger index=segments.selectedSegmentIndex;
        index=choose?(index+1)%count:MAX(0,MIN(count-1,index+delta));
        if (index!=segments.selectedSegmentIndex && [segments isEnabledForSegmentAtIndex:index]) {
            segments.selectedSegmentIndex=index;
            [segments sendActionsForControlEvents:UIControlEventValueChanged];
        }
    } else if ([item isKindOfClass:UISlider.class]) {
        UISlider *slider=(UISlider *)item;
        slider.value=MAX(slider.minimumValue,MIN(slider.maximumValue,slider.value+5*delta));
        [slider sendActionsForControlEvents:UIControlEventValueChanged];
    } else if ([item isKindOfClass:UIButton.class]) {
        UIButton *button=(UIButton *)item;
        void (^action)(NSInteger)=[_handlers objectForKey:button];
        if (action) action(choose?0:delta);
        else if (choose) {
            if (@available(iOS 17.4,*)) [button performPrimaryAction];
            else [button sendActionsForControlEvents:UIControlEventPrimaryActionTriggered];
        } else {
            // Left/right also navigate adjacent buttons in horizontal groups.
            NSInteger next=_index+delta;
            if (next>=0 && next<(NSInteger)items.count && items[next].superview==item.superview) {
                _index=next;
                [self draw:items[_index] scroll:YES];
            }
        }
    }
}
@end
