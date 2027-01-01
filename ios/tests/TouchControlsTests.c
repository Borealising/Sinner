#include "TouchControls.h"
#include <assert.h>
#include <stdio.h>

static void checkFrames(CGFloat w, CGFloat h, CGFloat inset, CGFloat top, CGFloat bottom, CGFloat aspect) {
    CGRect safe = CGRectMake(inset, top, w - 2*inset, h - top - bottom);
    SinnerTouchFrames f = SinnerMakeTouchFrames(CGSizeMake(w, h), safe, aspect);
    CGRect pause = CGRectMake((w - SinnerPauseWidth)/2, 0, SinnerPauseWidth, top + 84);
    CGRect all[18];
    for (int i = 0; i < 16; ++i) all[i] = f.buttons[i];
    all[16] = f.sticks[0];
    all[17] = f.sticks[1];
    for (int i = 0; i < 18; ++i) {
        assert(!CGRectIsEmpty(all[i]));
        assert(CGRectContainsRect(safe, all[i]));
        assert(!CGRectIntersectsRect(pause, all[i]));
        if (w >= 744 && h >= 512) {
            assert(CGRectGetWidth(all[i]) >= 44 && CGRectGetHeight(all[i]) >= 44);
        }
        for (int j = 0; j < i; ++j) assert(!CGRectIntersectsRect(all[i], all[j]));
    }
    assert(CGRectGetMaxX(all[8]) < CGRectGetMinX(all[10]));
    assert(CGRectGetMaxX(all[10]) < CGRectGetMinX(all[SinnerL3]));
    assert(CGRectGetMaxX(all[SinnerR3]) < CGRectGetMinX(all[11]));
    assert(CGRectGetMaxX(all[11]) < CGRectGetMinX(all[9]));
    assert(fabs(CGRectGetMidY(all[SinnerL3]) - CGRectGetMidY(all[8])) < 0.001);
    assert(CGRectGetMidY(all[SinnerR3]) == CGRectGetMidY(all[9]));
    assert(CGRectGetMidY(all[SinnerCross]) > CGRectGetMidY(all[13]));
    assert(fabs(CGRectGetMidX(all[SinnerCross]) - CGRectGetMidX(all[12])) < 0.001);
    assert(CGRectGetMaxY(all[SinnerCross]) < h/2 + 0.39*fmin(h, w/aspect));
    assert(CGRectGetMinX(all[16]) > w/2 && CGRectGetMaxX(all[17]) < w/2);
}

static void checkPoll(void) {
    const uint16_t cross = 1u << SinnerCross, circle = 1u << 13, left = 1u << 7;
    const uint16_t r3 = 1u << SinnerR3, l3 = 1u << SinnerL3;
    SinnerTouchInput pad = {0};
    SinnerTouchDown(&pad, cross);
    SinnerTouchUp(&pad, cross);
    assert(SinnerTouchSample(&pad) == 0x4000);
    assert(SinnerTouchSample(&pad) == 0);
    SinnerTouchDown(&pad, cross);
    SinnerTouchCancel(&pad, cross);
    assert(SinnerTouchSample(&pad) == 0);
    SinnerTouchDown(&pad, left);
    SinnerTouchDown(&pad, cross);
    for (int i = 0; i < 6; ++i) assert(SinnerTouchSample(&pad) == (left|cross));
    SinnerTouchUp(&pad, cross);
    assert(SinnerTouchSample(&pad) == left);
    SinnerTouchUp(&pad, left);
    SinnerTouchDown(&pad, cross);
    SinnerTouchUp(&pad, cross);
    SinnerTouchDown(&pad, circle);
    assert(SinnerTouchSample(&pad) == circle);
    SinnerTouchUp(&pad, circle);
    SinnerTouchDown(&pad, l3);
    SinnerTouchDown(&pad, r3);
    assert(SinnerTouchSample(&pad) == 0x0006);
    SinnerTouchUp(&pad, r3);
    assert(SinnerTouchSample(&pad) == l3);
    SinnerTouchUp(&pad, l3);
    assert(SinnerTouchSample(&pad) == 0);
}

int main(void) {
    const CGSize screens[] = {
        {1366,1024}, {1376,1032}, {1194,834}, {1180,820}, {1133,744},
        {1024,768}, {1024,640}, {1024,576}, {820,600}, {744,512}, {640,480}, {512,384}
    };
    const CGFloat ratios[] = {4.0/3, 16.0/10, 16.0/9};
    for (unsigned i = 0; i < sizeof(screens)/sizeof(*screens); ++i)
        for (unsigned j = 0; j < sizeof(ratios)/sizeof(*ratios); ++j) {
            checkFrames(screens[i].width, screens[i].height, 0, 0, 0, ratios[j]);
            checkFrames(screens[i].width, screens[i].height, 0, 24, 20, ratios[j]);
            checkFrames(screens[i].width, screens[i].height, 16, 30, 24, ratios[j]);
        }
    // Exercise fractional button diameters and frame positions while resizing.
    for (int w = 512; w <= 1600; w += 8)
        for (int h = 384; h <= w && h <= 1300; h += 8)
            for (unsigned j = 0; j < sizeof(ratios)/sizeof(*ratios); ++j)
                checkFrames(w, h, 0, 24, 20, ratios[j]);
    checkPoll();
    puts("Touch controls passed layout, resize, tap, hold and cancel tests.");
    return 0;
}
