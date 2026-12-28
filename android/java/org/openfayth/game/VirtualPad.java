package org.openfayth.game;

import org.libsdl.app.SDLActivity;
import org.libsdl.app.SDLControllerManager;

/** A virtual gamepad fed into SDL through its Java layer. */
final class VirtualPad {
    /** Negative, so it never collides with a real Android input device. */
    private static final int DEVICE_ID = -4242;
    // Bits are SDL_GameControllerButton values: a b x y back(4) start(6) L1(9) R1(10) d-pad(11..14).
    private static final int BUTTON_MASK = 0x1F | (1 << 6) | (0x3F << 9);
    // Left stick, right stick, triggers.
    private static final int AXIS_MASK = 0x3F;

    private boolean attached;

    void attach() {
        if (attached || SDLActivity.mBrokenLibraries) return;
        SDLControllerManager.nativeAddJoystick(DEVICE_ID, "OpenFayth Touch", "openfayth-touch",
                0, 0, false, BUTTON_MASK, 6, AXIS_MASK, 0, 0);
        attached = true;
    }

    void detach() {
        if (!attached || SDLActivity.mBrokenLibraries) return;
        SDLControllerManager.nativeRemoveJoystick(DEVICE_ID);
        attached = false;
    }

    void button(int keyCode, boolean down) {
        if (!attached) return;
        if (down) SDLControllerManager.onNativePadDown(DEVICE_ID, keyCode);
        else SDLControllerManager.onNativePadUp(DEVICE_ID, keyCode);
    }

    void axis(int axis, float value) {
        if (attached) SDLControllerManager.onNativeJoy(DEVICE_ID, axis, value);
    }
}
