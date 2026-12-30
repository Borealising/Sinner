# Build Sinner for iPad

This experimental port builds on OpenFayth 1.2.5 with [selected fixes through 1.3.5](UPSTREAM.md). Keep the generated sources, signed application, disc and personal data private. The port uses the upstream GPL-3.0-or-later terms. SDL 2.32.10 is built separately under its own license.

For 0.0.6, start with [on-device setup](ON_DEVICE.md). That build uses an empty, signed app with a Files importer and requires no disc on the build computer. The commands below describe the alternate Mac-translated build. Use a separate parent directory for each configuration to keep the generated files and Xcode products apart.

## Local build

Use a new folder on an Apple silicon Mac with Xcode, a signed-in development team, an iPad on iPadOS 17 or later, CMake 3.24 or newer, Python 3.9 or later and rustup. Keep the checkout in a dedicated parent directory. The scripts use sibling directories SDL, sdlbuild and apple. Run the following in that parent directory.

```sh
git clone --branch main https://github.com/Borealising/Sinner.git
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

Resolution selects the target size. FSR 1 renders the 3D scene one resolution step lower. It is available from 480p up. Choose 4:3, 16:10 or 16:9 under Camera view. Expand vertically keeps the wider horizontal field while filling a 4:3 viewport in supported 3D scenes. Scripted shots can expose gaps. Frame rate selects an interpolation target. Some effects and fast-forward can suspend interpolation. The screen's refresh rate also limits what you see. Graphics includes detailed models and shadows. Controls & Display includes touch opacity, button visibility, fonts and a performance counter. Audio & Language and Gameplay contain the volume, language, speed and balance settings.

Back up progress before updating. From Pause, Quick Save creates a numbered file under Documents/states. Quick Load at startup or during play lists the latest 20 snapshots and asks before replacing the current session. Use only trusted snapshots from the same disc and build. Use in-game save spheres for lasting progress in Documents/memcard0. Keep test progress separate from long-term saves.

## iPad controls and graphics in 0.0.4

- Drag either analog stick beyond its ring for full travel. Double-tap and hold for L3 or R3. The separate L3/R3 buttons also work. Controls & Display offers automatic hiding with a gamepad or keyboard. The pause button stays visible. Haptic feedback appears on devices that report hardware support.
- WASD moves the left stick. Arrows control the D-pad. Z, X, C and V map to Square, Cross, Circle and Triangle. Q/E and 1/3 control the shoulders. Return and Space send Start and Select. Escape requests Pause during play and Resume on the main pause panel. Leaving the active scene releases the touch buttons and requests Pause.
- Auto resolution is optional. It lowers working resolution under sustained slowdown or serious heat, with the selected resolution as the ceiling. A minute of nominal temperature and steady performance permits a step back up. FSR stops at the PS2 minimum. Very high resolutions can still exhaust memory before Auto intervenes.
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
