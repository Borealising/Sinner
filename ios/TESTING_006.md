# Sinner 0.0.6 · iPad test results

**Last verified save — Kilika Temple, Great Hall.** An English PAL New Game reached the temple on a 12.9-inch M2 iPad Pro running iPadOS 27.2. The iPad imported the disc, prepared the game in memory and compiled the initial Metal pipelines. Both an ordinary sphere save and a quick save reopened in separate launches with movement restored.

[Set up on iPad](ON_DEVICE.md) · [Roadmap](ROADMAP.md) · [Upstream fixes](UPSTREAM.md)

## What ran on the iPad

The test used the English Europe/Australia disc (SCES_504.90), detailed character models, a 60 fps target, 16:10 with expanded vertical framing and bilinear scaling at 1080p. Development builds added private input playback and timing probes. Scripted button presses followed the normal game route. Travel used up to 4× speed and the built-in scene skip. The timing samples below used normal game speed. Several sessions resumed from checkpoints during fixes and updates.

| Section | Checks completed |
| --- | --- |
| Zanarkand and the ruins | New Game, bridge, Ammes, first sphere, tanker, underwater escape, fire puzzle and both phases of Klikk |
| Salvage ship and Besaid | Tros, beach, an in-place update followed by title-screen Load, the temple puzzle and its optional chest, first summon and tutorials |
| Besaid to Kilika | Game Over and retry against Kimahri, party changes, Garuda, boarding, Sin’s fin, the underwater fight, a second update and a title-screen load at the dock |
| Kilika | The Sending, Lancet, Seed Cannon, healing, Sphere Grid movement and activation, Geneaux and Great Hall save recovery |

The playthrough stopped **before the Kilika trials**. The trip to Luca and the required Blitzball match are part of the planned 0.0.8 story test. No results are claimed for those scenes.

## Setup and recovery

| Local operation | Observation |
| --- | --- |
| Import an existing game.iso | 2.64 s in an upgrade test |
| Copy and verify a local file through the document picker delegate | 7.47 s for 4,598,169,600 bytes |
| Verify the installed copy again | 2.61 to 3.13 s during recovery tests |
| Prepare 524,583 words in memory | 9 to 10 ms and 28,688 KiB during recovery tests |
| Prepare initial Metal pipelines | 677 ms after expanding the pipeline set, 28 to 33 ms on subsequent recovery tests, 1,661 ms on the first launch of the final uninstrumented build |

These are individual observations. They exclude signing, provider downloads, logos and player input. The copy used a local file through the picker delegate. Third-party providers, iCloud downloads, an independent installation and a second iPad remain untested. The final signed build reopened the installed disc and reached the Glass startup panel. The unsigned package contained only the app executable, Info.plist and PkgInfo. Its executable code matched the signed build.

Cancelling at 10%, choosing an invalid small file and interrupting a replacement in progress all left the installed game recoverable. Relaunch removed the partial copy. All 27 test card files at the dock matched their backup. Each later save used an empty slot. All 30 earlier files still matched when the Great Hall save was added. Mac tests covered a wrong digest at the correct size, allocation and disk-sync failures, interrupted saves, pending file coordination and synthetic 0.0.5 save recovery. The app now blocks quick saves during an active card transaction. Back up both save types before updating.

## Gameplay fixes and input checks

- Waiting for pending field effects fixed a skip that could leave the underwater escape stuck. Seven skip timings passed on the Mac after the fix, up from one. An iPad replay also restored movement.
- Following the controlled character fixed a delayed return from a scene in Kilika. The same iPad inputs ended the skip 1,490 game ticks earlier. Movement worked immediately afterward. A separate replay preserved the earlier dream sequence.
- Two passes of 25 checks on the iPad exercised button handling, controller reconnection, keyboard release, pausing and layout changes. Rotating between landscape directions now releases held input. The orientation changes used the actual iPad display. Touch callbacks, controllers and keyboard events used simulated inputs. Physical accessories and haptic feedback still need hands-on testing.

## Frame delivery at normal speed

| Section | Sample | Result |
| --- | --- | --- |
| First bridge combat | About 60 s | Mean of 119 engine samples was 59.78 fps at 100% PAL speed. These samples count submissions. |
| Underwater boss on the way to Kilika | 81.24 s | 59.39 distinct Metal presentations/s at 100.01% PAL speed. The 95th percentile interval was 25.02 ms and the 99th was 29.18 ms. Nine intervals exceeded 40 ms. |
| Full-screen video during The Sending | 27.00 s | 49.91 distinct Metal presentations/s at full PAL speed. Video uses a different cadence from interpolated gameplay. |

The two Metal samples used drawable presentation timestamps. Both stayed at nominal thermal state with no empty queue observed at the audio sampling points. The mixer was muted for automated testing. These checks cannot establish audible continuity, lip sync or sustained thermal behavior. The [older bridge measurements](benchmarks/README.md) used a different build and disc. The 0.0.7 plan includes matched 60, 90 and 120 fps tests and 30-minute runs at fixed 1× and 2× internal resolutions.

## Language and edition coverage

| Disc | Local resource support | Portable import |
| --- | --- | --- |
| SCES_504.90 | English text, subtitles and voices | One verified revision |
| SCES_504.91 | French text and subtitles | Unsupported |
| SCES_504.92 | German text and subtitles | Unsupported |
| SCES_504.93 | Italian text and subtitles | Unsupported |
| SCES_504.94 | Spanish text and subtitles | Unsupported |
| SLPS_250.50 | Japanese voice source for the separate desktop tool | Unsupported |

Only the English disc was tested with the portable importer. The other entries describe the [PAL text reader](../crates/ffx-assets/src/language_pack.rs) and [voice reader](../crates/ffx-assets/src/voices.rs). The Japanese International layout is unsupported. Language packs are separate from disc installation. See [local text options](README.md#text-and-language-in-005). Keep game files, saves and raw diagnostic data private.
