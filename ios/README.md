# Build Sinner for iPad

This experimental port builds on OpenFayth 1.2.5 with [selected changes through 1.3.6](UPSTREAM.md). Keep the generated sources, signed application, disc and personal data private. The port uses the upstream GPL-3.0-or-later terms. SDL 2.32.10 is built separately under its own license.

For the portable iPad builds, start with [on-device setup](ON_DEVICE.md). That build uses an empty, signed app with a Files importer and requires no disc on the build computer. The commands below describe the alternate Mac-translated build. Use a separate parent directory for each configuration to keep the generated files and Xcode products apart.

## Local build

Use a new folder on an Apple silicon Mac with Xcode, a signed-in development team, an iPad on iPadOS 17 or later, CMake 3.24 or newer, Python 3.9 or later and rustup. Keep the checkout in a dedicated parent directory. The scripts use sibling directories SDL, sdlbuild and apple. Run the following in that parent directory.

```sh
git clone --branch v0.0.8-pre.2 https://github.com/Borealising/Sinner.git
cd Sinner
rustup toolchain install 1.100.1 --profile minimal --target aarch64-apple-ios
export RUSTUP_TOOLCHAIN=1.100.1
xcrun devicectl list devices
export TEAM="YOUR_TEAM_ID" DEVICE="YOUR_IPAD_UDID" BUNDLE="your.unique.bundle.id"
export ISO="/absolute/path/to/your/PAL.iso"
ios/prepare.sh "$ISO"
ios/install.sh "$ISO"
```

Use a dedicated bundle ID. Installation uses automatic development signing with Xcode. Keep the same team and bundle ID for subsequent updates. Once the disc is present, use the following commands to rebuild and install in place.

```sh
ios/compile.sh
ios/build.sh
ios/install.sh
```

The app looks for Documents/game.iso. The touch buttons emulate a PS2 pad. Cross confirms and Circle cancels in the English and French PAL versions. Choose Play on the native startup panel. Tap the pause button at the top center to reopen it while playing. Revert discards pending edits. Play or Resume applies them. Game menu opens the original interface for save states and GPU tests. Select still works in the title screen and during a game pause.

## Button shortcuts and optional cheats

Open **Controls & Display → Button Shortcuts → Add Shortcut**. Pick an action, choose buttons and tap **Done**. Tap **Play** or **Resume** to apply the changes. You can use touch buttons, a controller or mapped keyboard keys. Tap an assigned action to edit or clear it.

- The 31 new actions start unassigned. A single button keeps its normal game action. Use a combination to reduce unintended input. Two shortcuts cannot use the same combination or include all the buttons of another shortcut.
- **Quick Save** creates a new slot. Hold **Quick Load** for one second to load the newest quick save. This discards progress made since that snapshot. Use the pause panel to choose a specific slot.
- **Fast-forward** keeps its original button assignment, even when off. Change the speed under **Gameplay**. The **Random encounters** shortcut switches between no encounters and the normal rate.

Under **Gameplay → Optional cheats**, **Translate Al Bhed** displays translated dialogue without collecting any primers. Turn it off to return to the letters you have learned.

**Celestial Weapon Sigils** is available in a running game when the memory card is idle. Choose a missing sigil and confirm **Give & Resume** to add it and apply pending settings. Saving afterward keeps the item. Keep a separate save first if you plan to earn it through the game. Sigils have no shortcut and are never granted automatically.

## Graphics in 0.0.7

In **Graphics → Internal resolution**, select a fixed scale or **Height preset**. Choose **Play** or **Resume** to apply it. The dimensions shown under the selector describe the 3D scene before upscaling.

| Camera view | 1× Original | 2× |
| --- | --- | --- |
| 4:3 | 512 × 416 | 1024 × 832 |
| 16:10 | 614 × 416 | 1228 × 832 |
| 16:9 | 684 × 416 | 1368 × 832 |
| Either wide view with Expand vertically | 512 × 416 | 1024 × 832 |

For a full 4:3 iPad screen with a wide camera, choose **16:10** or **16:9** and turn on **Expand vertically (Beta)**. With expansion off, a wide picture leaves space above and below. In either mode, the pause button should sit at the horizontal center of the window at launch and after you return to the app.

The original pixels are rectangular. A 4:3 scene fills a 4:3 area on the display. Expanded framing keeps the wide camera’s horizontal view and reveals more of the scene above and below. Text, menus, painted backgrounds and movies can use a different size or framing.

- **1× Original** and **2×** hold the selected scene size. Selecting a fixed scale turns FSR 1 off. Auto resolution only acts on height presets. Display filters and Retina output are independent of the render size.
- **Height preset** offers 480p, 720p, 1080p, 1440p and 2160p. FSR 1 renders one step below the selected height and upscales to it. For example, 1080p with FSR 1 uses a 720-line scene. The 832-line fixed scale stays out of this sequence.
- If the GPU rejects a larger render target, Sinner retries once at 1× with reduced effects. The pause panel explains the fallback and keeps your saved choice. Apply another size or relaunch to try again. If the smaller target also fails, graphics setup can stop. Reducing the resolution cannot prevent every system memory termination.

Choose 4:3, 16:10 or 16:9 under Camera view. Some scripted shots can expose gaps in expanded view. Frame rate selects an interpolation target. Some effects and fast-forward can suspend interpolation. The screen's refresh rate also limits what you see. Graphics includes detailed models and shadows. Controls & Display includes touch opacity, button visibility, fonts and a performance counter. Audio & Language and Gameplay contain the volume, language, speed and balance settings.

Back up progress before updating. From Pause, Quick Save creates a numbered file under Documents/states. Quick Load at startup or during play lists the latest 20 snapshots and asks before replacing the current session. Use only trusted snapshots from the same disc and build. Use in-game save spheres for lasting progress in Documents/memcard0. Keep test progress separate from long-term saves.

## iPad controls and display

- Drag either analog stick beyond its ring for full travel. Double-tap and hold for L3 or R3. The separate L3/R3 buttons also work. Controls & Display offers automatic hiding with a gamepad or keyboard. The pause button stays visible. Haptic feedback appears on devices that report hardware support.
- WASD moves the left stick. Arrows control the D-pad. Z, X, C and V map to Square, Cross, Circle and Triangle. Q/E and 1/3 control the shoulders. Return and Space send Start and Select. Escape requests Pause during play and Resume on the main pause panel. Leaving the active scene releases the touch buttons and requests Pause. Losing the active audio output or receiving a system interruption also requests Pause. Choose Resume when you are ready. Opening the pause panel or the alternate game menu holds the buffered sound.
- Adaptive audio buffering starts with 180 ms of queued sound and reduces the target to 100 ms during steady play. Turn on **Audio & Language → Extra audio buffering** if you hear gaps. This keeps the 180 ms target. Choose **Resume** to apply the change. Quick Load clears the previous scene’s audio and waits for new sound.
- Auto resolution is optional. It lowers working resolution under sustained slowdown or serious heat, with the selected resolution as the ceiling. A minute of nominal temperature and steady performance permits a step back up. Auto can reach 416 lines. At that minimum there is no smaller input for FSR 1.
- With FSR 1 off, choose Bilinear, Crisp, Nearest, Bicubic, Bicubic + Sharpen or MetalFX Spatial on supported devices. Smooth edges is available with Bilinear. MetalFX is experimental. It scales smaller images to the fitted display area and uses bilinear sampling for downscaling. It waits for the engine and MetalFX queues in sequence, which can affect timing. Controls & Display → Retina output enables full panel resolution at a higher GPU cost.
- Quick Save creates a preview when a frame is available. Older states without pictures still load. Back Up Memory Card copies the current in-game card into a dated folder in Documents/Card Backups. This is a manual copy. It leaves live saves alone and excludes quick saves. To protect against app deletion, copy memcard0, states and Card Backups to another location using Files while the app is closed. No automatic restore is performed.

## Diagnostics

The latest session writes Documents/session.log. Apple CPU and resident memory readings use getrusage and Mach task information. GPU utilization may be unavailable. For the log use the following command with the same environment.

```sh
xcrun devicectl device copy from --device "$DEVICE" --domain-type appDataContainer --domain-identifier "$BUNDLE" --source Documents/session.log --destination session.log
```

## Text and language in 0.0.5

The startup and pause panels offer Original, HD (Cabin), HD Slim (Barlow Condensed) and additional fonts. Select MetalFX Spatial and a replacement font to enable Native text (Beta). This redraws supported interface layers at the fitted output size after scaling. Effects, movies and captures can retain the normal rendering path. The fine-grained font controls remain under Controls & Display.

Fresh settings prefer English. Explicit selections take precedence. English PAL includes English game text. On a French PAL base, Prefer English uses French game text until the English pack is installed. The Japanese International release has an English option, but uses a different file layout and cannot supply a pack through this importer.

To use your own English PAL disc with a French base, run the following from the repository root. Keep both images and the generated file outside the repository.

```sh
cargo run -p ffx-assets --example language_pack -- extract "/path/to/English-PAL.iso" "../language-english.bin" "/path/to/French-PAL.iso"
```

Copy language-english.bin into the app's Files directory beside game.iso. Relaunch the app and check Audio & Language → Game text. Keep in-game saves separate from quick snapshots. Previously captured snapshots can retain resident text.
