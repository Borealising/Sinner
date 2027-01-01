#pragma once
#include <CoreGraphics/CGGeometry.h>
#include <math.h>
#include <stdint.h>

// Indices are the bit positions used by the PS2 pad. The two stick zones
// follow the axis order (right first), independently of the click buttons.
enum { SinnerL3 = 1, SinnerR3 = 2, SinnerCross = 14, SinnerPauseWidth = 176 };
typedef struct {
    CGRect buttons[16];
    CGRect sticks[2];
} SinnerTouchFrames;

static inline CGRect SinnerCentered(CGFloat x, CGFloat y, CGFloat w, CGFloat h) {
    return CGRectMake(x - w / 2, y - h / 2, w, h);
}

static inline SinnerTouchFrames SinnerMakeTouchFrames(CGSize screen, CGRect safe, CGFloat aspect) {
    SinnerTouchFrames frames = {0};
    CGFloat w = screen.width, h = screen.height;
    if (w <= 0 || h <= 0 || CGRectIsEmpty(safe)) return frames;
    CGFloat side = fmax(CGRectGetMinX(safe), w - CGRectGetMaxX(safe));
    CGFloat bottom = CGRectGetMaxY(safe);
    CGFloat top = fmax(CGRectGetMinY(safe) + 28, fmin(64, h / 10));
    CGFloat compactHeight = 44;
    // The field action hint sits at the bottom of the *picture*. On an
    // unexpanded wide camera the lower black bar starts above the home bar.
    CGFloat picture = aspect > 0 ? fmin(h, w / aspect) : h;
    CGFloat prompt = fmin(bottom, h / 2 + 0.39 * picture);
    // The stick extends 2.8 + 1.075 button widths above the diamond.
    // Fit both limits on its center, including in short iPad windows.
    CGFloat clearance = top + compactHeight / 2 + 8;
    CGFloat d = fmin(64, (w - 2 * side) / 10);
    d = fmin(d, (prompt - clearance) / (1.65 + 2.8 + 1.075));
    d = fmin(d, (bottom - clearance) / (3.25 + 2.8 + 1.075));
    if (d <= 0) return frames;

    // Mirror L2 L1 L3 and R3 R1 R2. Reserve the invisible pause target
    // even when the pause icon itself is gone.
    CGFloat gap = 0.18 * d, edge = side + 0.29 * d;
    CGFloat room = w / 2 - SinnerPauseWidth / 2 - edge - 3 * gap;
    CGFloat width = fmin(1.42 * d, fmax(0, room / 3));
    const unsigned left[] = {8, 10, SinnerL3};
    const unsigned right[] = {9, 11, SinnerR3};
    for (int i = 0; i < 3; ++i) {
        CGFloat x = edge + width / 2 + i * (width + gap);
        frames.buttons[left[i]] = SinnerCentered(x, top, width, compactHeight);
        frames.buttons[right[i]] = SinnerCentered(w - x, top, width, compactHeight);
    }
    CGFloat x = side + 1.85 * d;
    CGFloat y = fmin(bottom - 3.25 * d, prompt - 1.65 * d);
    const CGPoint offsets[] = {{0, -1}, {1, 0}, {0, 1}, {-1, 0}};
    for (int i = 0; i < 4; ++i) {
        CGFloat dx = d * offsets[i].x, cy = y + d * offsets[i].y;
        frames.buttons[4+i] = SinnerCentered(x + dx, cy, 0.95*d, 0.95*d);
        CGFloat size = 12+i == SinnerCross ? d : 0.95*d;
        frames.buttons[12+i] = SinnerCentered(w - x + dx, cy, size, size);
    }
    frames.sticks[0] = SinnerCentered(w - x, y - 2.8*d, 2.15*d, 2.15*d);
    frames.sticks[1] = SinnerCentered(x, y - 2.8*d, 2.15*d, 2.15*d);
    CGFloat base = fmin(h - d, bottom - compactHeight / 2 - 6);
    frames.buttons[0] = SinnerCentered(w / 2 - d, base, 1.42*d, compactHeight);
    frames.buttons[3] = SinnerCentered(w / 2 + d, base, 1.42*d, compactHeight);
    return frames;
}

// UIKit may deliver touch-down and touch-up during a single SDL event
// pump. Preserve an unsampled face tap for one game poll. A later press
// supersedes it so two separate taps cannot become a shortcut chord.
typedef struct { uint16_t held, pending; } SinnerTouchInput;
static inline void SinnerTouchDown(SinnerTouchInput *input, uint16_t bit) {
    input->held |= bit;
    input->pending = bit & 0xf000;
}
static inline void SinnerTouchUp(SinnerTouchInput *input, uint16_t bit) {
    input->held &= ~bit;
}
static inline void SinnerTouchCancel(SinnerTouchInput *input, uint16_t bit) {
    input->pending &= ~bit;
    SinnerTouchUp(input, bit);
}
static inline uint16_t SinnerTouchSample(SinnerTouchInput *input) {
    uint16_t buttons = input->held | input->pending;
    input->pending = 0;
    return buttons;
}
