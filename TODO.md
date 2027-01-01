# OpenFayth desktop notes

> This list preserves upstream history. For Sinner on iPad, see the [roadmap](ios/ROADMAP.md) and [open issues](https://github.com/Borealising/Sinner/issues).

## Original to-do list

What is left, for whoever wants to carry the project on. Most useful first.

## First

- **Try OpenFayth Setup on real computers**, from the disc image to the running game, first of all on Windows. On Linux the
  complete game was built and started once, from the French disc; for Windows and handhelds only a test version without
  any disc has been built, on GitHub's machines.
- **Play the game from beginning to end** and report what differs from the original. This has never been done. The later
  parts of the game are the least tested.
- Known differences: water of the blitzball stadium in 16:9, a few places that show black, small missing effects.

## Then

- Android: try the APK made by OpenFayth Setup on more phones. It is linked with stand-ins for Android's libraries instead of
  Google's kit (`tools/setup/app/src/linker.rs`). The app's own screens are in English only. Only one phone has been tried,
  with OpenGL ES; Vulkan does not work on it, and sound is to be confirmed.
- Realistic shadows on Linux handhelds: confirm on a real one that the latest change makes them appear.
- Texture packs: try the categories other than the 3D scenery with a real pack.
- In-between pictures (frame rate above the original): a few effects that reuse the previous picture still turn them off. The
  log says which (`ENGINE smoothness`).
- Mac: neither the game nor OpenFayth Setup is built for it yet.

## Code

- Translate or remove the old launcher page (`game/ffx-play/src/launcher`), and simplify the names that a tool translated from
  French (`..._value`). The menu itself is translated in five languages (`ui_text.rs`).
- Remove the unused graphics path of the console from `ps2-rt` (see `docs/architecture.md`).
- Replace the parts of the runtime that still reproduce the console (threads, input/output processor interface).
- American, Japanese and International discs: each needs its own function map and addresses.
- Not planned: Nintendo 3DS (not powerful enough).
