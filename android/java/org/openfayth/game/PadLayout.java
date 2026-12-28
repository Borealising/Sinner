package org.openfayth.game;

/** Geometry of the on-screen pad. Plain Java, so the desktop preview renders the very same layout. */
public final class PadLayout {
    public static final int DPAD = 0, STICK = 1, CROSS = 2, CIRCLE = 3, SQUARE = 4, TRIANGLE = 5,
            L1 = 6, L2 = 7, R1 = 8, R2 = 9, SELECT = 10, START = 11, COUNT = 12;

    /** Center and half extents in pixels; round controls have hw == hh. */
    public static final class Control {
        public float cx, cy, hw, hh;
        public boolean round;
    }

    public final Control[] controls = new Control[COUNT];
    /** Pixels per layout unit (a dp, shrunk if the screen is smaller than 640 x 360 dp). */
    public final float unit;

    public PadLayout(int width, int height, float density, int left, int top, int right, int bottom) {
        float wdp = (width - left - right) / density;
        float hdp = (height - top - bottom) / density;
        unit = density * Math.min(1f, Math.min(hdp / 360f, wdp / 640f));
        float w = (width - left - right) / unit;
        float h = (height - top - bottom) / unit;
        // On tall screens (tablets) the thumbs rest higher than the bottom edge.
        float lift = Math.max(0f, Math.min(90f, (h - 420f) / 4f));
        float shoulder = Math.max(10f, h - 420f - lift) + 20f;

        rect(L2, 48, shoulder, 72, 40, left, top);
        rect(L1, 128, shoulder, 72, 40, left, top);
        rect(R2, w - 48, shoulder, 72, 40, left, top);
        rect(R1, w - 128, shoulder, 72, 40, left, top);
        circle(DPAD, 82, h - 198 - lift, 54, left, top);
        circle(STICK, 170, h - 70 - lift, 56, left, top);
        float fx = w - 104, fy = h - 150 - lift;
        circle(CROSS, fx, fy + 54, 29, left, top);
        circle(CIRCLE, fx + 54, fy, 29, left, top);
        circle(SQUARE, fx - 54, fy, 29, left, top);
        circle(TRIANGLE, fx, fy - 54, 29, left, top);
        rect(SELECT, w / 2 - 46, h - 28, 68, 30, left, top);
        rect(START, w / 2 + 46, h - 28, 68, 30, left, top);
    }

    private void circle(int id, float x, float y, float r, int left, int top) {
        rect(id, x, y, 2 * r, 2 * r, left, top);
        controls[id].round = true;
    }

    private void rect(int id, float x, float y, float w, float h, int left, int top) {
        Control c = new Control();
        c.cx = left + x * unit;
        c.cy = top + y * unit;
        c.hw = w / 2 * unit;
        c.hh = h / 2 * unit;
        controls[id] = c;
    }

    /** Control under the point (with a forgiving margin), or -1. */
    public int hit(float x, float y) {
        int best = -1;
        float bestDistance = 1f;
        for (int id = 0; id < COUNT; id++) {
            Control c = controls[id];
            float d;
            if (c.round) {
                d = (float) Math.hypot(x - c.cx, y - c.cy) / (c.hw * 1.22f);
            } else {
                float margin = 6 * unit;
                d = Math.max(Math.abs(x - c.cx) / (c.hw + margin), Math.abs(y - c.cy) / (c.hh + margin));
            }
            if (d <= bestDistance) {
                bestDistance = d;
                best = id;
            }
        }
        return best;
    }
}
