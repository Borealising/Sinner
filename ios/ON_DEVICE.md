# Sinner for iPad · On-device setup

Sinner can prepare the game and Metal pipelines on the iPad from one English PAL disc revision. You still need a signed app. See the [0.0.6 playthrough](TESTING_006.md) and [remaining work for 0.1](https://github.com/Borealising/Sinner/issues/9).

## For players

**[Try 0.0.10 Pre 3 for iPad](https://github.com/Borealising/Sinner/releases/download/v0.0.10-pre.3/Sinner-0.0.10-pre.3-iPadOS.ipa)** · [Release notes](https://github.com/Borealising/Sinner/releases/tag/v0.0.10-pre.3) · [SHA-256](https://github.com/Borealising/Sinner/releases/download/v0.0.10-pre.3/Sinner-0.0.10-pre.3-iPadOS.ipa.sha256)

**[Stable 0.0.9 IPA](https://github.com/Borealising/Sinner/releases/download/v0.0.9/Sinner-0.0.9-iPadOS.ipa)** · [Checksum](https://github.com/Borealising/Sinner/releases/download/v0.0.9/Sinner-0.0.9-iPadOS.ipa.sha256) · [Release notes](https://github.com/Borealising/Sinner/releases/tag/v0.0.9)

Both IPAs are unsigned and contain the empty app. The [0.0.10 Pre 3 preview](PLAYING.md#pre-3-on-ipad) is **build 18**. Its [automated checks](TESTING_DEV.md#pre-3--build-18) passed locally. Testing this build on a physical iPad is pending. You can skip the Xcode build steps when using the download. Back up your saves before switching signing methods. A different bundle ID can create a separate installation without your imported game or saves. Keep the old installation until you have checked the new one.

### Signing

[AltStore Classic](https://github.com/altstoreio/AltStore) can sign IPA files with your Apple account. Its standard setup uses [AltServer](https://faq.altstore.io/altstore-classic/altserver) on a Mac or Windows PC for installation and refresh. Free accounts generally need a [refresh every seven days](https://faq.altstore.io/altstore-classic/your-altstore). Sinner does not need JIT. We verified the Build 18 package. Earlier developer-signed builds ran on an M2 iPad Pro. We have yet to test installation or refresh through AltStore Classic. [AltStore PAL](https://faq.altstore.io/altstore-pal-v.-altstore-classic) requires notarized apps.

### Game and shader setup

1. Use a signed installation of the preview on a compatible iPad. The development target is iPadOS 17 or later. Hardware testing so far covers one 12.9-inch M2 iPad Pro.
2. Keep your own **uncompressed English Europe/Australia PAL ISO** accessible on the device through Files. This preview accepts the verified SCES_504.90 dump, exactly 4,598,169,600 bytes. Other editions, pressings with different bytes, archives and compressed disc formats are outside this test.
3. Allow at least **4.6 GB of additional free space** for Sinner’s private copy, plus room for the app, caches and saves. A cloud file provider may need space and connectivity to retrieve a file. For offline setup, use a local ISO.
4. Open Sinner, tap **Choose ISO in Files** and select the ISO. If you updated a previous installation under the same app identifier, **Import existing game.iso** checks the disc already in Documents. Sinner tries a space-saving local clone for this upgrade and can fall back to copying. Keep the app in the foreground as it checks the file. In 0.0.10 Pre 3, [Pause Import](#resuming-an-import-in-the-development-build) keeps the unfinished copy. In 0.0.9, cancelling or interrupting the copy requires starting it again.
5. The startup panel shows when the Metal shaders are ready. Choose **Play** after setup. The initial black screen runs faster until the first logo. Press Start to reach the title and select New Game. For a first test on the M2 iPad Pro, try **Graphics Presets → Balanced** and **Gameplay → Fast-forward → Off**. See the [iPad measurements and limitations](TESTING_009.md).

To pause, tap near the top center and then tap the pause icon. On a controller press **Select** (**−** on Switch). Use the D-pad or left stick to navigate the [Glass pause menu](README.md#glass-pause-menu).

Sinner verifies its installed copy each launch. If setup says it is waiting for Sinner to be active, bring the app to the foreground and close any system overlay. Setup continues from the verified copy. To choose a replacement, tap **Cancel** during verification and choose another ISO. A new import replaces a previous installation only after validation. The app never writes to the selected original. It stores the imported ISO under Application Support, excluded from backup. Keep your source disc and a separate copy of your saves. The memory card and snapshots stay in the app’s Documents folder, separate from the imported disc. Different bundle IDs have separate data. Deleting the app can remove all of its data.

### Resuming an import in the development build

**Pause Import** keeps a private copy of the bytes already transferred. They take up space until you finish or discard the import. If you close Sinner, the same choices appear on the next launch.

| What you see | What to do |
| --- | --- |
| **Choose Same ISO to Resume** | Select the same uncompressed ISO. Sinner compares everything it already copied before appending the remaining bytes. A mismatch leaves the unfinished copy in place. |
| **Finish Checking Copy** | The copy is complete. Restart the full integrity check without selecting the original again. |
| **Recheck installed game** | Verify and play your previous installation while keeping your paused import. |
| **Discard Unfinished Copy** | Confirm to free the space and start over. This removes only the unfinished copy. |

Sinner verifies the entire private copy against the supported English PAL disc before replacing the installation. If the full check finds a different image, Sinner removes that rejected copy. Your source file, previous installation and saves stay in place. Sinner keeps no link to the original file provider.

The next screen shows six Metal setup stages. These count completed groups of work. The time per stage varies. **Pause Import** applies to disc copying and verification. If the app closes during shader preparation, open it again to rebuild from the installed disc.

### Before updating or reinstalling

In 0.0.9, use **Memory Card & Backups → Back Up Memory Card**, open the dated copy and choose **Export Backup to Files**. In **Quick Load**, select **••• → Export to Files** for each snapshot you want to keep. Save the copies outside Sinner. Backups inside the app can disappear when you remove it.

In the development build, **Export Saves to Files** can prepare [several quick saves and the current card together](PLAYING.md#moving-several-saves-in-the-development-build).

In build 18, copy **Save Folders** in Files as well as the original save directories before switching installations. **Transfer Settings** does not include progress. See the [playthrough folder guide](PLAYING.md#pre-3-on-ipad).

After moving to a different installation, finish the disc setup. **Import Card Backup** adds a copy to the list. Open it and confirm the restore before Play. **Import Quick Save** always creates a new slot. [Save and recovery guide](PLAYING.md)

## How it works

The signed engine contains the public PAL address map, CPU interpreter, renderer and shader source. The game function crates and battle module tables are empty in this configuration. The iPad reads the user’s program and creates a table of decoded instructions in RAM. The table has no executable pages or JIT requirement. If a word changes, execution falls through to the existing decoder. The renderer prepares Metal pipelines locally. Launching the app again rebuilds the in-memory table without reimporting the ISO.

This approach costs memory and can take longer to boot than the translated build. Startup speed and shader preparation time depend on the device. Interpolation inserts display frames while preserving PAL timing. Certain effects can temporarily disable it.

## Building the empty app

Use a fresh source tree in its own parent folder. For 0.0.10 Pre 3, run `git clone --branch v0.0.10-pre.3 https://github.com/Borealising/Sinner.git` and enter the Sinner directory. The [Mac prerequisites](README.md#local-build) still apply to developers preparing the app. Use Python 3.10 or newer and the iOS Rust target. No disc is needed to build this version.

For a local, unsigned test package, run the following from the source root.

```sh
ios/package-preview.sh
```

The output is `../Sinner-Preview.ipa`. It contains the executable, Info.plist and PkgInfo. The published IPA also includes `Notices.txt` with the project and third-party licenses. Neither package includes a developer profile. Both require signing. Use a separate signing identifier for tests if another installation holds saves you want to keep.

For a developer-signed test on an attached iPad, set TEAM, DEVICE and BUNDLE as described in [the build notes](README.md#local-build). Then run the following from the source root.

```sh
ios/prepare.sh --portable
ios/install.sh
```

Use a separate checkout for the original translated path. Its preparation command still takes the image on the Mac. Keep translated output, game data and signed builds private.

## Developer checks

```sh
ios/tests/run.sh
python3 -B tools/test_portable.py
python3 tools/generate.py --portable
cargo test --locked --manifest-path game/Cargo.toml --profile quick -p ffx-dispatch -p ffx-play
```

See the [regression guide](REGRESSION.md) for the full CI commands and optional private checks.

For the Glass menu, pair a physical Switch controller with the iPad. A virtual SDL controller skips UIKit’s extra button events. During play, press **B** and confirm that the game handles it and Glass stays closed. Press **−** to open Glass, navigate with the D-pad, then press **−** on the main panel to resume. Check that a held button causes only one transition. With a keyboard connected, check Escape and F2 separately. The session log identifies pause requests from Select and keyboard shortcuts.

Test setup with a small file, a same-size invalid image, cancellation and a forced restart during import. Verify the previous copy and card survive. Repeat with a valid local file. Start without a snapshot, save at a sphere, quit, reopen and load from the game menu. Test a second device before defining the minimum hardware. A complete playthrough and distribution approval remain open.

See [credits](../CREDITS.md) and [licensing](../LICENSE). This preview contains no game image. Do not include ISO data, saved games or personal paths in reports.
