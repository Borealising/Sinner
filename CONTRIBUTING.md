# Contributing

Sinner targets iPadOS. Start with the [iPad roadmap](ios/ROADMAP.md), [setup guide](ios/ON_DEVICE.md) and [upstream changes](ios/UPSTREAM.md). The supported iPad disc is English Europe/Australia PAL (`SCES_504.90`).

See the [regression guide](ios/REGRESSION.md) for the disc-free checks and the separate, optional private replay procedure.

## Nothing from the game

Never commit, attach to an issue or link to: disc images, the executable or parts of it, BIOS or IRX files, generated
code (`game/generated`), programs built from it, extracted textures, models, sounds, voices, films or texts, screenshots
used as test data, memory cards or save states.

`python3 tools/check_clean.py` looks for the common mistakes. Run it before each commit; the continuous integration
runs it as well. It is a safety net, not a proof.

## Language

**Write everything new in English**: file names, identifiers, comments, messages and menu texts. Much of the existing
code is still in French; a gradual translation is welcome, in separate pull requests that change nothing else.

Some comments cite working notes (`ds/…`, `runs/…`, `NOTES.md`) or former modules (`rendu_natif…`, `ps2-gs-front`) that are not
part of this repository.

## Working without the game

```sh
cargo check --workspace --all-targets
cargo test --workspace
python3 tools/generate.py --stub      # empty crates instead of the game's code
cargo check --manifest-path game/Cargo.toml
```

Run the portable interpreter checks in a clean checkout. Generation modes share `game/generated`. Keep any private generation in another checkout.

```sh
python3 -B tools/test_portable.py
python3 tools/generate.py --portable
cargo test --locked --manifest-path game/Cargo.toml --profile quick -p ffx-dispatch -p ffx-play
```

On macOS with Xcode, `sh ios/tests/run.sh` runs the iPad fixtures and `sh ios/tests/check-ui.sh` checks the portable interface against the iPhoneOS SDK. Neither launches the game or requires signing.

## Working with your disc

These optional upstream tests read private files. The executable example below targets the **French** function map (`SCES_504.91`). It does not change which disc the iPad importer accepts. Leave these variables unset for game-free tests.

```sh
FFX_ISO="/path/to/game.iso" cargo test -p ffx-engine
FFX_ELF="/path/to/SCES_504.91" cargo test -p ps2-analyze -p ps2-emit -p r5900
```

- `game/generated/` is overwritten: fix the translator, never its output.
- A change in `ps2-emit`, `gen-modules` or `tools/` must say how the generated code changed. The `sha256` in
  `game/generated/GENERATED.json` covers all of it.
- For a visual fix, compare with the original game (a console, or PCSX2), and describe the scene and what differs.
- Other versions of the game need their own function map and addresses. Open an issue before starting: it is a large task.

## Where knowledge comes from

Do not use leaked source code or material under an incompatible licence. Say in the pull request when something comes
from another project, and add it to `CREDITS.md`.

Contributions are accepted under GPL-3.0-or-later.
