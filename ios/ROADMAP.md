# Sinner roadmap · 0.1 to 1.0

[Current release checks](#release-checks) · [Beyond 0.1](#beyond-01) · [Test evidence](#tested-so-far) · [Milestones](https://github.com/Borealising/Sinner/milestones)

## 0.1 · Playable on iPad

For **0.1**, a player with an iPad and an English Europe/Australia PAL image (SCES_504.90) should be able to install Sinner, build the game and shaders on the iPad, and finish the story. The player needs no Mac, remote builder or developer tools. The [0.1 milestone](https://github.com/Borealising/Sinner/milestone/1) carries forward the six release checks from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios/blob/ab2e6df45870852f0a29ddd4612b0845dff87703/ios/ROADMAP.md). Sinner uses OpenFayth, so the two projects need separate playthroughs, saves and renderer tests.

## Building on iPad

[On-device setup](https://github.com/Borealising/Sinner/issues/9) is a release requirement. The [portable iPad build](ON_DEVICE.md) imports and verifies the English PAL disc, prepares its program in RAM and creates Metal pipelines on iPad. Independent distribution of the signed app, second-device testing and offline recovery still need verification.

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
| **[0.0.10 Pre 2 · Touch controls](TESTING_DEV.md#pre-2--build-17)** | Check × near objects, during dialogue and in battle. Try short taps, holds and the new L3 and R3 positions on different iPad sizes. |
| **[0.0.10 Pre 3 · Build 18](TESTING_DEV.md#pre-3--build-18)** | Run [automated checks](REGRESSION.md) and verify the OpenFayth 1.3.8 changes, folder isolation, settings transfer, recent saves and playtime on iPad. |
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

## Beyond 0.1

The goal for **Sinner 1.0** is a single iPhone and iPad app for *Final Fantasy X*, *Eternal Calm*, *Final Fantasy X-2 International* and the supported bonus content. Each title should work offline after setup with the player's own media. The current preview supports **FFX on iPad only**.

These are release goals with tests for completion. The order of the 0.6–0.8 work is provisional. [GitHub milestones](https://github.com/Borealising/Sinner/milestones) track each stage. Dates depend on hardware and playthrough results.

### 0.2 · FFX on iPhone and iPad

Complete the story from New Game to the ending on both iOS and iPadOS. Start with a clean installation on each, choose the supported disc in Files, prepare the game and shaders locally, then relaunch and play offline.

- Check touch targets, text, safe areas, movie framing and Glass on small and large iPhones and on iPad. Every required action must be possible with touch alone and with a controller.
- Test phone calls, app switching, a disconnected controller, a cold launch and an in-place update. Recover a card and a quick save on each device family.
- Publish a support table with the models and OS versions tested, usable presets, sustained frame pacing, memory use, heat and audio sync.

### 0.3 · FFX and Eternal Calm

Offer *Eternal Calm* as an optional follow-up to FFX. Identify and document a supported source that players can import from their own media. Verify subtitles, audio sync, seeking, pause and resume through the end on both device families. Keep the viewing position separate from game saves. FFX must remain playable when the extra is absent.

### 0.4 · Refinement and save portability

Polish text, framing, controller navigation, sound and performance. Verify a round trip for FFX save-sphere progress from iPad to iPhone and back. Show the source, destination, edition and slot before import. Write a new copy, keep the original and offer recovery if the transfer stops halfway.

**HD Remaster compatibility is a research goal.** Investigate regular in-game saves from *Final Fantasy X/X-2 HD Remaster*, starting with FFX. Revisit X-2 after its runtime can load and save. Document each tested platform, edition and direction separately. Compare party, inventory, playtime and story flags after loading, advancing and saving again in the destination. Leave unsupported files untouched. Quick saves capture a particular runtime and are outside this interchange goal.

### 0.5 · FFX-2 International foundations

Begin work on [*Final Fantasy X-2 International + Last Mission*](https://www.jp.square-enix.com/archive/ffx2inter/). Evaluate whether to develop a separate OpenFayth-style runtime first. Keep title-specific loading, game logic, disc checks, caches and save formats behind a small interface. Reuse Glass, input and prompts, graphics presets, audio controls, recovery tools and regression checks.

The first proof is a repeatable boot into a controllable scene, a battle and an in-game save that reloads after relaunch. Verify FFX still starts and restores its own saves unchanged.

### 0.6 · FFX-2 International in Sinner

Integrate the runtime into Sinner. Import FFX-2 independently on iPhone and iPad and play through Chapter 1. Cover mission selection, battles, dressphere changes, cutscenes, save points and cold loads. Switch back to FFX and verify that each game reads only its own saves and caches.

### 0.7 · FFX-2 story and branching routes

Complete a New Game through the credits on both device families. Test alternate mission choices, chapter transitions, representative ending paths and New Game Plus. Keep a checklist of verified routes and regression cases for progression blockers.

### 0.8 · Bonus content and compatibility

Target *Last Mission* and the remaining supported extras. Verify installation, completion and resume for each entry. Check *Eternal Calm* again alongside both games. Repeat update, recovery, audio and sustained performance tests across the collection. Document gaps by edition and device.

### 0.9 · The collection launcher

Build an original title selector with the clarity and polish of the HD Remaster collection. Give each game and bonus its own destination, indicate what is installed and offer **Continue** directly from the last played title. Make it easy to see which title and save will open.

Check first launch, a library with only one game, missing media, interrupted imports and switching between titles offline. Support controller focus, touch, larger text and reduced motion. Entry and exit must preserve progress and release the previous game's memory.

### 1.0 · Sinner Definitive Edition

Deliver both games and the supported bonus content in one app for iOS and iPadOS. Require complete playthroughs of FFX and FFX-2, end-to-end checks of *Eternal Calm* and the supported extras, and clean installations and upgrades on both device families. Publish the content and device compatibility tables, setup and recovery guides, and sustained performance results. Resolve known progression blockers and save-loss bugs before release.

## Tested so far

After the 0.0.5 tag, [the model loader fix](https://github.com/Borealising/Sinner/commit/2565c4485040fc40d55c9d4f1502b7f31c002440) was verified on an M2 iPad Pro. English PAL quick saves reopened at the first bridge battle, the boss and the first sphere. Both detailed actors loaded. These tests still used a Mac-built app.

The [Pre 3 tests](TESTING_DEV.md#pre-3--build-18) used synthetic fixtures. The latest hardware checks below belong to earlier builds.

| Hardware | Edition | Evidence at release |
| --- | --- | --- |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.10 Pre 2](TESTING_DEV.md#pre-2--build-17) verified the contextual × cue, combat targeting and save preservation with scripted inputs. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.9](TESTING_009.md) covers card and quick save recovery, graphics timing, restart and controller input. The controller tests used a virtual SDL device on the iPad. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.8](TESTING_008.md) covers Kilika, the Luca match and the Glass controller fix. Assisted runs used separate test saves. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.7](TESTING_007.md) verified fixed scales, graphics recovery, audio timing, app switching and save integrity. [Sustained 1× play](TESTING_007.md#sustained-play) averaged 59.45 fps in bridge combat. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | [0.0.6](TESTING_006.md) imported locally and reached Kilika Temple. Tested checkpoint recovery and landscape changes. |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | 0.0.5 booted in English. New Game reached Sphere Grid selection and the opening scene. |
| 12.9-inch M2 iPad Pro | French PAL (SCES_504.91) | Earlier builds reached the bridge and first save sphere. Card and snapshot tests used disposable progress. [0.0.4 measurements](benchmarks/README.md) cover short battles only. |

Other devices, a full playthrough and sustained performance at 2× and higher remain unverified. [Report a result](https://github.com/Borealising/Sinner/issues/new?template=problem.md) in text. Keep game content, logs, saves, personal paths and device identifiers private.
