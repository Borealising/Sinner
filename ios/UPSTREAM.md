# OpenFayth changes in Sinner 0.0.6 development

Sinner keeps its [OpenFayth 1.2.5 base](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701). We reviewed [upstream through 1.3.5](https://github.com/mugigi/OpenFayth/compare/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701...b8d544b8605458ee1d3952013a83a6a511fcadf4) and adapted the following changes from mugigi/OpenFayth under GPL-3.0-or-later.

| Upstream | Changes included |
| --- | --- |
| [1.3.0](https://github.com/mugigi/OpenFayth/commit/f233acd3dfe12cea80e0991f7eba1524ca61b978) | Keep the programmed audio loop address when a voice starts. Give the renderer time to recover after a scene loads. |
| [1.3.1](https://github.com/mugigi/OpenFayth/commit/8a4a7690d0d3a414dff3f778e1c3024be92cc836) | Preserve pending texture and model uploads when redrawing a paused scene, including changes to detailed characters. |
| [1.3.2](https://github.com/mugigi/OpenFayth/commit/90e5cdeb49c96d31742e0144004a43d91bdba38c) | Interpolate Sphere Grid motion while the player and grid stay the same. Keep node selection on game frames. |
| [1.3.3](https://github.com/mugigi/OpenFayth/commit/5be41b5689e59a64af93995b4a90fc0401ddc630) | Keep party names beside HP in widescreen battles. |
| [1.3.4](https://github.com/mugigi/OpenFayth/commit/b378f7560cac2595fa274f8b88572e8a6e9d0e84) | Draw original frames needed by blur, snapshots and previous-frame effects in order, allowing interpolation during battle transitions. |
| [1.3.5](https://github.com/mugigi/OpenFayth/commit/73e294a9e8d76878c7bc1a886b308cf2eae2c66b) | Evict older character textures during long scenes. Avoid dropping the target frame rate after an isolated hitch. |

The default budgets for decoded character textures and texture arrays are 32 MiB each. A texture pack raises the decoded budget to 256 MiB. Recently used textures may exceed these budgets. Check actual memory on the iPad during long scenes.

The desktop updater, separate dynamically loaded game library, inactive game rewrites and desktop menus remain outside this port. Sinner retains its Metal surface, aspect ratios, Files importer and [English PAL model loader](https://github.com/Borealising/Sinner/commit/2565c4485040fc40d55c9d4f1502b7f31c002440). We left out the upstream cheat that makes Wakka's Blitzball prizes easier to win so testing in Luca uses the original reward rules.

## Reproduce the host checks

From the repository root, run the engine and sound tests. The second command needs a GPU.

```sh
cargo test --locked -p ffx-engine -p ffx-sound
cargo test --locked -p ffx-engine --lib -- weather::trials:: --ignored --test-threads=1
```

On Apple M1 with Rust 1.100.1, 161 engine tests, 9 sound tests and both additional Metal checks passed. The optional PCSX2 audio comparison needs separate local fixtures and was skipped. These checks cover the libraries. The iPad test should also check the opening battle for repeated or missing effects, pause and resume with detailed models, and change characters on the Sphere Grid.
