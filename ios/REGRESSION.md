# Sinner regression checks

Use the same [disc-free checks as CI](../.github/workflows/ci.yml) on every change. A private replay can verify one checkpoint or a sequence of inputs later. Only a physical iPad can verify how the app looks, sounds and responds on that device.

## Public checks

Run from the repository root in a **fresh checkout**. The two generator commands replace the generated workspace. Never run them over a local disc build you want to keep.

```sh
python3 tools/check_clean.py
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
python3 tools/generate.py --stub
cargo check --locked --manifest-path game/Cargo.toml
python3 -B tools/test_portable.py
python3 -B tools/test_ipad_replay.py
python3 tools/generate.py --portable
cargo test --locked --manifest-path game/Cargo.toml --profile quick \
  -p ffx-dispatch -p ffx-play --features ffx-play/replay-checks
```

On a Mac with the iPhoneOS SDK, also run both scripts. They work without signing or an attached device.

```sh
sh ios/tests/run.sh
sh ios/tests/check-ui.sh
```

| Check | What a failure means |
| --- | --- |
| Repository scan and stub check | A file may contain private material or a build may have acquired an undeclared dependency. |
| Workspace and portable tests | Check the named runtime, renderer, interpreter, settings or input test first. The player library and binary repeat the same tests. |
| Replay fixtures | A fake player exercises input timing, isolation, save and reload, checksum errors, missing frames, unexpected prompts, process failures and report privacy. It contains no game data. |
| iPad tests | Eight small programs cover imports, saves, graphics, controllers, touch, playtime, settings files and folder isolation. |
| iPad interface | Clang checks the Objective-C sources against the arm64 iPad SDK. This does not exercise UIKit events. |

On a GPU host, the two optional weather tests create synthetic inputs. They need no disc.

```sh
cargo test --locked -p ffx-engine --lib weather:: -- --ignored --test-threads=1
```

## Optional private replay

This section **launches the game** when you run the last command. Keep it off CI. Use a trusted local player, a copy of your own English PAL `SCES_504.90` ISO and **copies** of compatible snapshots. Keep the plan, snapshots, card, disc and report outside the checkout. Never attach saves or raw logs to an issue.

Build the private player in a portable checkout on a POSIX host. This step only compiles the program.

```sh
python3 tools/generate.py --portable
cargo build --locked --manifest-path game/Cargo.toml --profile quick \
  -p ffx-play --bin ffx-play --features replay-checks
```

Save a plan as `routes.json` beside the copied checkpoints. This synthetic example shows the format. Replace every time and expected result with observations from your own checkpoint.

```json
{
  "version": 1,
  "cases": [{
    "id": "test-bridge",
    "state": "fixture.ffxsnap",
    "start": 100,
    "frames": 20,
    "inputs": [[3, "CROSS", 2], [6, "LSTICK=0,128+R1", 3]],
    "save_at": 10,
    "checks": [
      {"at": 2, "battle": true, "prompt": true},
      {"at": 6, "prompt": false},
      {"at": 20, "scene": "Player", "place": 10, "paused": false}
    ]
  }]
}
```

- `start` is the absolute VBlank counter of the loaded snapshot. Look for `SNAPSHOT-SAVE vbl=` or `SNAPSHOT-LOAD resumed` in a private log. All other times count VBlanks from that point, starting at 1.
- Each optional input gives an offset, buttons and duration. Use [pad names](../crates/ps2-rt/src/padscript.rs) joined by `+`. Stick axes range from 0 to 255 with 128 at rest.
- Each case requires at least one assertion. Test a scene (`Player`, `Play`, `Page` or `Doubt`), place number or one or more flags. The prompt flag reports the contextual × cue. A cue alone cannot prove that the correct object was examined. Check a later state too.
- Optional `save_at` writes to a new temporary slot. A second process reloads it at that exact counter and must advance at least 12 more VBlanks.
- Use simple case IDs without names or other identifying details. Only those IDs, counts, test outcomes and short errors appear in the report.

Set `private` to your separate test directory. Omit `--card` for a fresh temporary card. This last command starts the player.

```sh
python3 -B tools/ipad_replay.py --suite "$private/routes.json" \
  --player game/target/quick/ffx-play --iso "$private/game.iso" \
  --card "$private/memcard0" --timeout 90 > "$private/report.json"
```

The runner checks the ISO size and SHA-256, copies each saved state and card to a temporary directory, and sets private save, settings and cache paths. It accepts legacy snapshots without a checksum and verifies the checksum on marked saves. Each process runs without SDL and uses logical VBlanks. The deadline applies separately to each launch. A failed case returns a nonzero exit status. Replay instrumentation is excluded from iPad builds.

## iPad checks after a change

Use a signed test build and disposable copies of the card and snapshots. Back up [all playthrough folders](PLAYING.md#pre-3-on-ipad) before any update.

1. Verify a clean import, an interrupted import and a relaunch offline. Check Metal setup and cached startup separately.
2. Open both a short and a long save list. Load an older entry, queue two new saves, switch apps during a write and verify both files after returning. Recover a copy into a new slot. Switch folders twice and check the original card and snapshots.
3. Check × facing away from an object, facing it, after confirming dialogue, during an attack and at the next command. Check Switch B and minus, navigation in Glass, prompt changes on disconnect and touch fallback.
4. Transfer a settings file through Files. Cancel once, preview and revert once, then apply and relaunch. Check playtime with Glass open and the device locked.
5. Compare the bridge, Besaid water, battle transitions and the in-game Help pages. Listen at normal speed before and after fast-forward, a load and a return from the background. Compare display sizes, shadows, custom text and missing-font fallback.

Record the device, OS, build, settings, observed result and any failure. Keep hardware findings separate from replay and fixture results in [the test log](TESTING_DEV.md).
