package org.openfayth.game;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import android.os.Build;
import android.util.SparseIntArray;
import android.view.DisplayCutout;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;

/** Transparent overlay above the game surface. Touches outside the controls fall through. */
final class TouchControls extends View {
    private static final int ROLE_DPAD = 0, ROLE_STICK = 1, ROLE_BUTTONS = 2;
    private static final int UP = 1, DOWN = 2, LEFT = 4, RIGHT = 8;
    /** Android key code per control id; 0 for the d-pad, the stick and the analog triggers. */
    private static final int[] KEYS = {
            0, 0,
            KeyEvent.KEYCODE_BUTTON_A, KeyEvent.KEYCODE_BUTTON_B,
            KeyEvent.KEYCODE_BUTTON_X, KeyEvent.KEYCODE_BUTTON_Y,
            KeyEvent.KEYCODE_BUTTON_L1, 0, KeyEvent.KEYCODE_BUTTON_R1, 0,
            KeyEvent.KEYCODE_BUTTON_SELECT, KeyEvent.KEYCODE_BUTTON_START};
    private static final int[] DIRECTIONS = {
            KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN,
            KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT};

    private final VirtualPad pad = new VirtualPad();
    private final boolean haptics;
    /** 0 to 100; 50 is the normal look, 0 hides the drawing but the buttons still work. */
    private final int opacity;
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private final RectF box = new RectF();
    private final SparseIntArray roles = new SparseIntArray();

    private PadLayout layout;
    private boolean shown = true;
    private int pressed;          // bit per control id
    private int directions;       // UP | DOWN | LEFT | RIGHT
    private float stickX, stickY;

    TouchControls(Context context, boolean haptics, int opacity) {
        super(context);
        this.opacity = opacity;
        this.haptics = haptics;
        line.setStyle(Paint.Style.STROKE);
        line.setStrokeCap(Paint.Cap.ROUND);
        line.setStrokeJoin(Paint.Join.ROUND);
        text.setTextAlign(Paint.Align.CENTER);
        text.setFakeBoldText(true);
    }

    /** Shows the controls and plugs the virtual gamepad in. */
    void reveal() {
        shown = true;
        pad.attach();
        invalidate();
    }

    /** A physical gamepad took over: release everything and unplug the virtual one. */
    void conceal() {
        releaseAll();
        pad.detach();
        shown = false;
        invalidate();
    }

    void releaseAll() {
        roles.clear();
        apply(0, 0, 0f, 0f);
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldW, int oldH) {
        buildLayout();
    }

    @Override
    public WindowInsets onApplyWindowInsets(WindowInsets insets) {
        post(this::buildLayout);
        return super.onApplyWindowInsets(insets);
    }

    private void buildLayout() {
        if (getWidth() == 0 || getHeight() == 0) return;
        int left = 0, top = 0, right = 0, bottom = 0;
        WindowInsets insets = getRootWindowInsets();
        if (Build.VERSION.SDK_INT >= 28 && insets != null && insets.getDisplayCutout() != null) {
            DisplayCutout cutout = insets.getDisplayCutout();
            left = cutout.getSafeInsetLeft();
            top = cutout.getSafeInsetTop();
            right = cutout.getSafeInsetRight();
            bottom = cutout.getSafeInsetBottom();
        }
        releaseAll();
        layout = new PadLayout(getWidth(), getHeight(), getResources().getDisplayMetrics().density,
                left, top, right, bottom);
        invalidate();
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (layout == null) return false;
        int action = event.getActionMasked();
        int index = event.getActionIndex();
        boolean down = action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN;
        if (!shown) {
            // The first touch only brings the controls back.
            if (down) reveal();
            return false;
        }
        boolean lifted = action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP;
        if (down) {
            int hit = layout.hit(event.getX(index), event.getY(index));
            if (hit < 0 && action == MotionEvent.ACTION_DOWN) return false;
            if (hit >= 0) {
                int role = hit == PadLayout.DPAD ? ROLE_DPAD : hit == PadLayout.STICK ? ROLE_STICK : ROLE_BUTTONS;
                roles.put(event.getPointerId(index), role);
                pad.attach();
            }
        }
        if (action == MotionEvent.ACTION_CANCEL) {
            releaseAll();
            return true;
        }

        int buttons = 0, dirs = 0;
        float x = 0f, y = 0f;
        for (int i = 0; i < event.getPointerCount(); i++) {
            if (lifted && i == index) continue;
            int role = roles.get(event.getPointerId(i), -1);
            float px = event.getX(i), py = event.getY(i);
            if (role == ROLE_BUTTONS) {
                int hit = layout.hit(px, py);
                if (hit > PadLayout.STICK) buttons |= 1 << hit;
            } else if (role == ROLE_DPAD) {
                PadLayout.Control c = layout.controls[PadLayout.DPAD];
                float dx = px - c.cx, dy = py - c.cy;
                double distance = Math.hypot(dx, dy);
                if (distance > c.hw * 0.22f) {
                    // Eight ways: an axis counts when within 67.5 degrees of it.
                    double limit = distance * 0.383;
                    if (dx > limit) dirs |= RIGHT;
                    if (dx < -limit) dirs |= LEFT;
                    if (dy > limit) dirs |= DOWN;
                    if (dy < -limit) dirs |= UP;
                }
            } else if (role == ROLE_STICK) {
                PadLayout.Control c = layout.controls[PadLayout.STICK];
                float reach = c.hw * 0.75f;
                x = (px - c.cx) / reach;
                y = (py - c.cy) / reach;
                float length = (float) Math.hypot(x, y);
                if (length > 1f) {
                    x /= length;
                    y /= length;
                }
            }
        }
        if (lifted) roles.delete(event.getPointerId(index));
        apply(buttons, dirs, x, y);
        return true;
    }

    private void apply(int buttons, int dirs, float x, float y) {
        for (int id = PadLayout.CROSS; id < PadLayout.COUNT; id++) {
            boolean now = (buttons & (1 << id)) != 0;
            if (now == ((pressed & (1 << id)) != 0)) continue;
            if (id == PadLayout.L2 || id == PadLayout.R2) {
                int axis = id == PadLayout.L2 ? 4 : 5;
                // SDL takes the first value of an axis as its rest position: send rest first.
                pad.axis(axis, -1f);
                if (now) pad.axis(axis, 1f);
            } else {
                pad.button(KEYS[id], now);
            }
            if (now) tick();
        }
        for (int i = 0; i < 4; i++) {
            boolean now = (dirs & (1 << i)) != 0;
            if (now == ((directions & (1 << i)) != 0)) continue;
            pad.button(DIRECTIONS[i], now);
            if (now) tick();
        }
        if (x != stickX || y != stickY) {
            if (stickX == 0f && stickY == 0f) {
                pad.axis(0, 0f);
                pad.axis(1, 0f);
            }
            pad.axis(0, x);
            pad.axis(1, y);
        }
        pressed = buttons;
        directions = dirs;
        stickX = x;
        stickY = y;
        invalidate();
    }

    private void tick() {
        if (haptics) performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
    }

    /** Colour with its opacity scaled by the player's setting. */
    private int tint(int color) {
        return Math.min(255, (color >>> 24) * opacity / 50) << 24 | (color & 0xFFFFFF);
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (!shown || layout == null || opacity == 0) return;
        float u = layout.unit;
        for (int id = 0; id < PadLayout.COUNT; id++) {
            PadLayout.Control c = layout.controls[id];
            boolean on = (pressed & (1 << id)) != 0
                    || (id == PadLayout.DPAD && directions != 0)
                    || (id == PadLayout.STICK && (stickX != 0f || stickY != 0f));
            box.set(c.cx - c.hw, c.cy - c.hh, c.cx + c.hw, c.cy + c.hh);
            fill.setColor(tint(on ? 0x66FFFFFF : 0x3C000000));
            line.setStrokeWidth(2 * u);
            line.setColor(tint(0x96FFFFFF));
            float corner = c.round ? c.hw : 10 * u;
            canvas.drawRoundRect(box, corner, corner, fill);
            canvas.drawRoundRect(box, corner, corner, line);
            line.setStrokeWidth(3 * u);
            line.setColor(tint(0xBEFFFFFF));
            drawSymbol(canvas, id, c, u);
        }
    }

    private void drawSymbol(Canvas canvas, int id, PadLayout.Control c, float u) {
        float r = c.hh * 0.45f;
        switch (id) {
            case PadLayout.CROSS:
                canvas.drawLine(c.cx - r, c.cy - r, c.cx + r, c.cy + r, line);
                canvas.drawLine(c.cx - r, c.cy + r, c.cx + r, c.cy - r, line);
                break;
            case PadLayout.CIRCLE:
                canvas.drawCircle(c.cx, c.cy, r * 1.15f, line);
                break;
            case PadLayout.SQUARE:
                canvas.drawRect(c.cx - r, c.cy - r, c.cx + r, c.cy + r, line);
                break;
            case PadLayout.TRIANGLE:
                path.reset();
                path.moveTo(c.cx, c.cy - r * 1.25f);
                path.lineTo(c.cx + r * 1.1f, c.cy + r * 0.7f);
                path.lineTo(c.cx - r * 1.1f, c.cy + r * 0.7f);
                path.close();
                canvas.drawPath(path, line);
                break;
            case PadLayout.DPAD: {
                float a = c.hw * 0.27f, l = c.hw * 0.8f;
                path.reset();
                path.moveTo(c.cx - a, c.cy - l);
                path.lineTo(c.cx + a, c.cy - l);
                path.lineTo(c.cx + a, c.cy - a);
                path.lineTo(c.cx + l, c.cy - a);
                path.lineTo(c.cx + l, c.cy + a);
                path.lineTo(c.cx + a, c.cy + a);
                path.lineTo(c.cx + a, c.cy + l);
                path.lineTo(c.cx - a, c.cy + l);
                path.lineTo(c.cx - a, c.cy + a);
                path.lineTo(c.cx - l, c.cy + a);
                path.lineTo(c.cx - l, c.cy - a);
                path.lineTo(c.cx - a, c.cy - a);
                path.close();
                canvas.drawPath(path, line);
                break;
            }
            case PadLayout.STICK: {
                float travel = c.hw * 0.4f;
                fill.setColor(tint(0x70FFFFFF));
                canvas.drawCircle(c.cx + stickX * travel, c.cy + stickY * travel, c.hw * 0.5f, fill);
                break;
            }
            default: {
                String[] names = {"L1", "L2", "R1", "R2", "SELECT", "START"};
                text.setColor(tint(0xDCFFFFFF));
                text.setTextSize((id >= PadLayout.SELECT ? 11 : 16) * u);
                canvas.drawText(names[id - PadLayout.L1], c.cx, c.cy - (text.ascent() + text.descent()) / 2, text);
            }
        }
    }
}
