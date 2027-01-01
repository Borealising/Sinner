# Sinner on iPad · Road to 0.1

For **0.1**, a player with an iPad and an English Europe/Australia PAL image (SCES_504.90) should be able to install Sinner, build the game and shaders on the iPad, and finish the story. The player needs no Mac, remote builder or developer tools. The [0.1 milestone](https://github.com/Borealising/Sinner/milestone/1) carries forward the six release checks from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios/blob/ab2e6df45870852f0a29ddd4612b0845dff87703/ios/ROADMAP.md). Sinner uses OpenFayth, so the two projects need separate playthroughs, saves and renderer tests.

## Building on iPad

[On-device setup](https://github.com/Borealising/Sinner/issues/9) is a release requirement. The [0.0.6 preview](ON_DEVICE.md) imports and verifies the English PAL disc, prepares its program in RAM and creates Metal pipelines on iPad. Independent distribution of the signed app, second-device testing and offline recovery still need verification.

1. Install an empty app on a stock iPad. Select an image in Files. Confirm the edition, integrity and space required before committing the import.
2. Prepare the game and shaders locally with visible progress. Allow cancellation and recovery after an interruption. Preserve the last working installation and all saves.
3. Start New Game, play through the bridge with detailed models, save, quit and relaunch offline. Verify that updates can rebuild the caches independently of the memory card and snapshots.
4. Repeat from a clean install on another supported iPad. Publish the minimum OS and hardware, import time, storage use, peak memory and measured frame pacing. Test other editions separately.

## Preview sequence

| Version | What to verify |
| --- | --- |
| **0.0.5 · Published preview** | [Build locally](README.md), choose a language and text style, compare camera modes and try the opening battles. Test quick saves and memory cards separately. See [current evidence](#tested-so-far). |
| **[0.0.6 · Kilika checkpoint](TESTING_006.md)** | Prepare English PAL and Metal pipelines on iPad. Play from New Game to Kilika Temple, save and resume after updates. The [original plan](https://github.com/Borealising/Sinner/issues/8) extends beyond this checkpoint. |
| **[0.0.7 · iPad preview](TESTING_007.md)** | Test fixed 1× and 2× render sizes for at least 30 minutes each. Compare detailed models at 60, 90 and 120 fps on the bridge. Check sound, heat, memory, frame pacing, Auto, FSR 1 and MetalFX fallback. |
| **[0.0.8 · Luca checks](TESTING_008.md)** | Kilika trials, a Luca tournament checkpoint, equipment, Sphere Grid and save recovery. A complete iPad playthrough through the ending remains open for 0.1. |
| **[0.0.9 · Playthrough tools](TESTING_009.md)** | Verify save management, card recovery, graphics presets, controller layouts, dynamic prompts and selected OpenFayth 1.3.7 changes. Test a clean build and an in-place upgrade. |
| **[0.0.10 Pre 1 · Setup and transfers](TESTING_DEV.md#pre-1--build-15)** | Test resumable imports, Metal setup progress, save checks, transfers, controller switching and the reorganized preset list on hardware. |
| **[0.0.10 Pre 2 · Touch controls](TESTING_DEV.md)** | Check × near objects, during dialogue and in battle. Try short taps, holds and the new L3 and R3 positions on different iPad sizes. |
| **0.1** | Pass all seven checks below on the iPad-built game. A save-loss or progression bug takes priority over the planned order. |

## Release checks

| Goal | Passing result |
| --- | --- |
| [On-device build](https://github.com/Borealising/Sinner/issues/9) | Install, import English PAL, prepare the game and shaders locally, then play and reload offline without a computer. |
| [Story](https://github.com/Borealising/Sinner/issues/1) | Complete New Game through the ending on one supported disc with normal player controls. |
| [Rendering](https://github.com/Borealising/Sinner/issues/2) | Remember 1× and 2×, verify both internal dimensions, preserve menus and movie framing, and recover safely to 1×. |
| [Saves](https://github.com/Borealising/Sinner/issues/3) | Restore the card and quick saves after a cold launch, interruption, backup and in-place update. |
| [Controls](https://github.com/Borealising/Sinner/issues/4) | Repeat movement and combat with touch and a gamepad. Verify keyboard input, disconnection, rotation and app switching. |
| [Performance and audio](https://github.com/Borealising/Sinner/issues/5) | Measure each scale for 30 minutes on hardware, tracking frame intervals, audio sync, resident memory and thermal state. |
| [Installation](https://github.com/Borealising/Sinner/issues/6) | Reproduce a clean iPad installation and upgrade. Document hardware, OS, edition, render size and last verified section. |

[Language support](https://github.com/Borealising/Sinner/issues/7) spans releases. Inventory text and voice options by disc, verify glyphs, subtitles and fallback, and keep language packs on the player's device.

## Tested so far

After the 0.0.5 tag, [the model loader fix](https://github.com/Borealising/Sinner/commit/2565c4485040fc40d55c9d4f1502b7f31c002440) was verified on an M2 iPad Pro. English PAL quick saves reopened at the first bridge battle, the boss and the first sphere. Both detailed actors loaded. These tests still used a Mac-built app.

| Hardware | Edition | Evidence at release |
| --- | --- | --- |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.9](TESTING_009.md) covers card and quick save recovery, graphics timing, restart and controller input. The controller tests used a virtual SDL device on the iPad. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.8](TESTING_008.md) covers Kilika, the Luca match and the Glass controller fix. Assisted runs used separate test saves. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.7](TESTING_007.md) verified fixed scales, graphics recovery, audio timing, app switching and save integrity. [Sustained 1× play](TESTING_007.md#sustained-play) averaged 59.45 fps in bridge combat. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.6](TESTING_006.md) imported locally and reached Kilika Temple. Tested checkpoint recovery and landscape changes. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | 0.0.5 booted in English. New Game reached Sphere Grid selection and the opening scene. |
| 12.9-inch M2 iPad Pro | French PAL (SCES_504.91) | Earlier builds reached the bridge and first save sphere. Card and snapshot tests used disposable progress. [0.0.4 measurements](benchmarks/README.md) cover short battles only. |

Other devices, a full playthrough and sustained performance at 2× and higher remain unverified. [Report a result](https://github.com/Borealising/Sinner/issues/new?template=problem.md) in text. Keep game content, logs, saves, personal paths and device identifiers private.
