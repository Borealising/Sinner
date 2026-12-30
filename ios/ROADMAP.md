# Sinner on iPad · Road to 0.1

For **0.1**, a player should be able to finish the main story on a physical iPad and choose a clearer 2× image while keeping the original resolution available. The [0.1 milestone](https://github.com/Borealising/Sinner/milestone/1) carries forward the six release checks from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios/blob/ab2e6df45870852f0a29ddd4612b0845dff87703/ios/ROADMAP.md). Sinner uses OpenFayth, so the two projects need separate playthroughs, saves and renderer tests.

## Preview sequence

| Version | What to verify |
| --- | --- |
| **0.0.5 · Current preview** | [Build locally](README.md), choose a language and text style, compare camera modes and try the opening battles. Test quick saves and memory cards separately. See [current evidence](#tested-so-far). |
| [0.0.6](https://github.com/Borealising/Sinner/issues/8) | Reach Besaid from New Game, save, update and continue through the required Blitzball sequence in Luca. Test input recovery, camera resizing, bridge pacing with detailed models and language availability. |
| 0.0.7 | Compare 30-minute runs at 1× and 2×. Check sound, heat, memory and frame pacing. Repeat under load with Auto and MetalFX fallback. |
| 0.0.8 | Continue the same playthrough through the ending. Verify the Sphere Grid, equipment, required minigames and scene transitions. Reproduce blockers from local saves. |
| 0.0.9 | Test the release candidate from a clean checkout and as an upgrade. Replay fixes and publish the device and disc compatibility table with gaps marked. |
| **0.1** | Pass all six checks below. A save-loss or progression bug takes priority over the planned order. |

## Release checks

| Goal | Passing result |
| --- | --- |
| [Story](https://github.com/Borealising/Sinner/issues/1) | Complete New Game through the ending on one supported disc with normal player controls. |
| [Rendering](https://github.com/Borealising/Sinner/issues/2) | Remember 1× and 2×, verify both internal dimensions, preserve menus and movie framing, and recover safely to 1×. |
| [Saves](https://github.com/Borealising/Sinner/issues/3) | Restore the card and quick saves after a cold launch, interruption, backup and in-place update. |
| [Controls](https://github.com/Borealising/Sinner/issues/4) | Repeat movement and combat with touch and a gamepad. Verify keyboard input, disconnection, rotation and app switching. |
| [Performance and audio](https://github.com/Borealising/Sinner/issues/5) | Measure each scale for 30 minutes on hardware, tracking frame intervals, audio sync, resident memory and thermal state. |
| [Installation](https://github.com/Borealising/Sinner/issues/6) | Reproduce the local build and document hardware, OS, edition, render size and last verified section. |

[Language support](https://github.com/Borealising/Sinner/issues/7) spans releases. Inventory text and voice options by disc, verify glyphs, subtitles and fallback, and keep language packs on the player's device.

## Tested so far

| Hardware | Edition | Evidence at release |
| --- | --- | --- |
| 12.9-inch M2 iPad Pro | English PAL (SCES_504.90) | 0.0.5 booted in English. New Game reached Sphere Grid selection and the opening scene. |
| 12.9-inch M2 iPad Pro | French PAL (SCES_504.91) | Earlier builds reached the bridge and first save sphere. Card and snapshot tests used disposable progress. [0.0.4 measurements](benchmarks/README.md) cover short battles only. |

Other devices, a full playthrough and sustained thermal behavior remain unverified. [Report a result](https://github.com/Borealising/Sinner/issues/new?template=problem.md) in text. Keep game content, logs, saves, personal paths and device identifiers private.
