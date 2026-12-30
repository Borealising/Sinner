# Sinner 0.0.6 for iPad · On-device setup

This experimental build tests [the on-device requirement for 0.1](https://github.com/Borealising/Sinner/issues/9). It is based on [Sinner main after 0.0.5](https://github.com/Borealising/Sinner/commit/1f80610d336a8e36e7fb027f8980b02d3524a521). The preview is separate from that release. The game and shader preparation work on the iPad. Installing the app still requires an appropriate signing and distribution method.

## For players

1. Use a signed installation of the preview on a compatible iPad. The development target is iPadOS 17 or later. Hardware testing so far covers one 12.9-inch M2 iPad Pro.
2. Keep your own **uncompressed English Europe/Australia PAL ISO** accessible on the device through Files. This preview accepts the verified SCES_504.90 dump, exactly 4,598,169,600 bytes. Other editions, pressings with different bytes, archives and compressed disc formats are outside this test.
3. Allow at least **4.6 GB of additional free space** for Sinner’s private copy, plus room for the app, caches and saves. A cloud file provider may need space and connectivity to retrieve a file. For offline setup, use a local ISO.
4. Open Sinner, tap **Choose ISO in Files** and select the ISO. If you updated a previous installation under the same app identifier, **Import existing game.iso** checks the disc already in Documents. Sinner tries a space-saving local clone for this upgrade and can fall back to copying. Keep the app in the foreground as it checks the file. Cancel stops the current import. If setup is interrupted, reopen the app and choose the file again.
5. The startup panel shows when the Metal shaders are ready. Choose **Play** after setup. Wait through the initial black screen. Press Start to reach the title and select New Game. For a first test on the M2 iPad Pro, try 1440p, 60 fps, graphics detail on and speed 1×. Bilinear gave the highest measured frame rate with Retina enabled and a target of 120.

Sinner verifies its installed copy each launch. To choose a replacement, tap **Cancel** during verification and choose another ISO. A new import replaces a previous installation only after validation. The app never writes to the selected original. It stores the imported ISO under Application Support, excluded from backup. Keep your source disc and a separate copy of your saves. The memory card and snapshots stay in the app’s Documents folder, separate from the imported disc. Different bundle IDs have separate data. Deleting the app can remove all of its data.

## How it works

The signed engine contains the public PAL address map, CPU interpreter, renderer and shader source. The game function crates and battle module tables are empty in this configuration. The iPad reads the user’s program and creates a table of decoded instructions in RAM. The table has no executable pages or JIT requirement. If a word changes, execution falls through to the existing decoder. The renderer prepares Metal pipelines locally. Launching the app again rebuilds the in-memory table without reimporting the ISO.

This approach costs memory and can take longer to boot than the translated build. Startup speed and shader preparation time depend on the device. Interpolation inserts display frames while preserving PAL timing. Certain effects can temporarily disable it.

## Building the empty app

Use a fresh source tree in its own parent folder. Run `git clone --branch dev https://github.com/Borealising/Sinner.git` and enter the Sinner directory. The [Mac prerequisites](README.md#local-build) still apply to developers preparing the app. Use Python 3.10 or newer and the iOS Rust target. No disc is needed to build this version.

For a local, unsigned test package, run the following from the source root.

```sh
ios/package-preview.sh
```

The output is `../Sinner-Preview.ipa`. It contains the executable, Info.plist and PkgInfo. It requires signing before use. It does not carry an Apple developer profile. Use a fresh signing identifier if another installation holds saves you want to keep.

For a developer-signed test on an attached iPad, set TEAM, DEVICE and BUNDLE as described in [the build notes](README.md#local-build). Then run the following from the source root.

```sh
ios/prepare.sh --portable
ios/install.sh
```

Use a separate checkout for the original translated path. Its preparation command still takes the image on the Mac. Keep translated output, game data and signed builds private.

## Developer checks

```sh
python3 -B tools/test_portable.py
python3 tools/generate.py --portable
cargo test --locked --manifest-path game/Cargo.toml --profile quick -p ffx-dispatch -p ffx-play
```

Test setup with a small file, a same-size invalid image, cancellation and a forced restart during import. Verify the previous copy and card survive. Repeat with a valid local file. Start without a snapshot, save at a sphere, quit, reopen and load from the game menu. Test a second device before defining the minimum hardware. A complete playthrough, sustained thermal tests and distribution approval remain open.

See [credits](../CREDITS.md) and [licensing](../LICENSE). This preview contains no game image. Do not include ISO data, saved games or personal paths in reports.
