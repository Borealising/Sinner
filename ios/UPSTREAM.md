# OpenFayth changes in Sinner for iPad

Sinner keeps its [OpenFayth 1.2.5 base](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701). Our first review covered [upstream through 1.3.5](https://github.com/mugigi/OpenFayth/compare/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701...b8d544b8605458ee1d3952013a83a6a511fcadf4) and we continue to adapt selected changes from mugigi/OpenFayth under GPL-3.0-or-later.

## 0.0.10 Pre 3

We compared [1.3.7 through 1.3.8](https://github.com/mugigi/OpenFayth/compare/b650ef6bfd1c0a8da76d5b99bdff2cd4c10feb42...68ea04c735d5bcc5d74b6d536b0584b768a58452) and adapted the changes below from [OpenFayth 1.3.8](https://github.com/mugigi/OpenFayth/releases/tag/setup-v1.3.8). The upstream endpoint is `68ea04c735d5bcc5d74b6d536b0584b768a58452`. The iPad preview keeps Sinner's portable disc importer, Glass, Metal presentation, controller prompts, 16:10 and expanded camera.

| Area | Integration in build 18 |
| --- | --- |
| Menus and type | Main menu Help pages from [ramboCoder965](https://github.com/mugigi/OpenFayth/issues/19), character and text changes, and optional local fonts for text and digits. |
| Rendering | Battle fog depth, tiled shadows, Besaid water, transition shards, detailed character mouths, effects, motion, ambient changes and optional GPU timing with `FFX_GPU_TIMES` on supported backends. |
| Screen size | Glass derives display and double-display heights from the actual screen and framing, with a 4320p ceiling. The original 416 and 832 line modes keep their existing meaning. Texture allocation failure preserves the requested setting while falling back to 1×. |
| Sound | Fast-forward can preserve music speed or mute voices and effects. A load or restart clears queued audio from the previous timeline. |
| Saves | A worker writes snapshots in order, reports completion and finishes pending writes before a load. iPadOS can grant extra background time. Sinner keeps file validation, recovery and replacement safeguards. Players can choose local folders for separate playthroughs. |

Save folders are inside Sinner's Documents directory. They take effect on the next app launch. External provider paths, the desktop setup and updater, and Android storage choices remain outside this iPad port. Recent saves, playtime, settings transfer and the [regression suite](REGRESSION.md) are Sinner additions. See [test coverage](TESTING_DEV.md#pre-3--build-18) for outstanding hardware work.

## 0.0.9

We compared [1.3.6 through 1.3.7](https://github.com/mugigi/OpenFayth/compare/06de79ec90cb2edf26fefe44f1f8b659ee57e976...b650ef6bfd1c0a8da76d5b99bdff2cd4c10feb42) and adapted selected changes from [mugigi's 1.3.7 release](https://github.com/mugigi/OpenFayth/releases/tag/setup-v1.3.7). The iPad app continues to use the portable runtime and Glass.

| Area | What changed on iPad |
| --- | --- |
| Startup and restart | The initial black screen advances faster up to the logos. The normal speed setting takes over there. **Restart Game** resets the session inside the running app after confirmation. |
| Frame pacing | Interpolation starts with the requested cap directly. Sinner keeps its iPad display timing at 60 fps. The FPS overlay has a separate sample window. Glass shows the VSync request and the active output mode. |
| Rendering | Water sampling, distance checks for actors, 16:9 battle HUD positioning, Sphere Grid links, glow and particles. Heavy additive effects can draw at half width and height. If the smaller target is unavailable they stay in the ordinary pass. |
| Sound | The driver releases abandoned sequences after jumps and when an older snapshot is restored. This addresses a cause of missing audio later in the game. |
| Gameplay and controls | The Besaid beach save sphere light correction checks the event and attached effect first. Controller vibration uses the game's output and SDL. Strength starts at Off and a test pulse is available in Glass. |
| Diagnostics | The last completed graphics test saves the 17 timing rows in **speed_test.txt** in Files. |

We retained the iPad importer, its exact English PAL disc checks, the existing iPad cache budget and manual updates. Desktop setup, process relaunch, background title-image loading and the larger desktop texture cache remain upstream. The [test report](TESTING_009.md) describes the coverage and outstanding hardware checks.

## 0.0.8 Pre 1

Sinner adapts the iPad changes from [OpenFayth 1.3.6](https://github.com/mugigi/OpenFayth/commit/06de79ec90cb2edf26fefe44f1f8b659ee57e976). The Mac setup application and desktop updater remain upstream. Sinner keeps its own iPad setup and Glass interface.

- Auron’s detailed model uses the battle torso when he moves his arm out of his coat. The rest of the model stays detailed. The English PAL disc still uses its original file numbering.
- Realistic shadows reuse static scenery, update moving scenery independently, and halve the mask width and height at scene heights of 1,000 pixels or more. Targets are allocated on demand. If the GPU rejects an allocation, the game keeps its original shadows.
- The [button editor](README.md#button-shortcuts-and-optional-cheats) covers 31 supported actions. It uses the upstream settings keys. Desktop window controls and actions for cheats absent from Sinner are omitted.
- Al Bhed translation is optional and leaves the primer inventory unchanged. Each of the seven sigils requires individual confirmation in a live session. Loading a snapshot clears pending grants.

### Checks for this prerelease

On a Mac, the portable interpreter reopened separate copies of two English PAL battle snapshots. Both runs exercised the alternate torso with detailed models. The 1080p run used a half-resolution shadow mask. At 720p the mask stayed at full resolution with shadows on characters. These were short functional checks.

On an M2 iPad Pro, a development-signed update from 0.0.7 reopened the existing English PAL import, prepared the shaders and reached the startup panel. Quick saves, previews and memory card files matched their backups byte for byte. The new controls, item grants and a full playthrough still need hands-on iPad testing. Installation through AltStore remains unverified.

## What 0.0.6 and 0.0.7 share

On 30 December 2026, OpenFayth’s main branch was ten commits ahead of the common base. Sinner [adapted six sets of changes](https://github.com/Borealising/Sinner/commit/8914a14760f3776c805fd84f4e697a199125f41a) for its iPad runtime. The [two commits after 1.3.5](https://github.com/mugigi/OpenFayth/compare/73e294a9e8d76878c7bc1a886b308cf2eae2c66b...b8d544b8605458ee1d3952013a83a6a511fcadf4) update the dependency lockfile, Mac build runner and desktop setup packer. Neither changes gameplay on iPad.

| Upstream | Changes included |
| --- | --- |
| [1.3.0](https://github.com/mugigi/OpenFayth/commit/f233acd3dfe12cea80e0991f7eba1524ca61b978) | Keep the programmed audio loop address when a voice starts. Give the renderer time to recover after a scene loads. |
| [1.3.1](https://github.com/mugigi/OpenFayth/commit/8a4a7690d0d3a414dff3f778e1c3024be92cc836) | Preserve pending texture and model uploads when redrawing a paused scene, including changes to detailed characters. |
| [1.3.2](https://github.com/mugigi/OpenFayth/commit/90e5cdeb49c96d31742e0144004a43d91bdba38c) | Interpolate Sphere Grid motion while the player and grid stay the same. Keep node selection on game frames. |
| [1.3.3](https://github.com/mugigi/OpenFayth/commit/5be41b5689e59a64af93995b4a90fc0401ddc630) | Keep party names beside HP in widescreen battles. |
| [1.3.4](https://github.com/mugigi/OpenFayth/commit/b378f7560cac2595fa274f8b88572e8a6e9d0e84) | Draw original frames needed by blur, snapshots and previous-frame effects in order, allowing interpolation during battle transitions. |
| [1.3.5](https://github.com/mugigi/OpenFayth/commit/73e294a9e8d76878c7bc1a886b308cf2eae2c66b) | Evict older character textures during long scenes. Avoid dropping the target frame rate after an isolated hitch. |

The default budgets for decoded character textures and texture arrays are 32 MiB each. A texture pack raises the decoded budget to 256 MiB. Recently used textures may exceed these budgets. Check actual memory on the iPad during long scenes.

The upstream save importer, desktop updater, separate dynamically loaded game library, inactive game rewrites and desktop menus remain outside this port. Sinner uses its own memory cards and quick saves. Sinner retains its Metal surface, aspect ratios, Files importer and [English PAL model loader](https://github.com/Borealising/Sinner/commit/2565c4485040fc40d55c9d4f1502b7f31c002440). We left out the upstream cheat that makes Wakka's Blitzball prizes easier to win so testing in Luca uses the original reward rules.

## Additional 0.0.7 checks

Sinner 0.0.6 already kept the programmed loop address in its default mixer. The [same upstream fix](https://github.com/mugigi/OpenFayth/commit/f233acd3dfe12cea80e0991f7eba1524ca61b978) now covers the fallback SPU2 mixer. A regression test exercises playback beyond the first block and checks that a later loop marker overrides the register. The iPad benchmarks use the default mixer.

The iPad also retains its own overlay layout and language selection. Several upstream features, including title smoothing, renamed voice pack detection and separate enemy HP scaling, remain outside this preview.

## Reproduce the host checks

From the repository root, run the engine and sound tests. The last command needs a GPU.

```sh
cargo test --locked -p ffx-engine -p ffx-sound
cargo test --locked -p ps2-rt --lib iop::spu2::
cargo test --locked -p ffx-engine --lib -- weather::trials:: --ignored --test-threads=1
```

On Apple M1 with Rust 1.100.1, 161 engine tests, 9 sound tests and both additional Metal checks passed. The optional PCSX2 audio comparison needs separate local fixtures and was skipped. These checks cover the libraries. The iPad test should also check the opening battle for repeated or missing effects, pause and resume with detailed models, and change characters on the Sphere Grid.
