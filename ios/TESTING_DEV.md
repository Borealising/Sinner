# Sinner 0.0.10 test results

## Pre 3 · Build 18

**[Unsigned iPad prerelease](https://github.com/Borealising/Sinner/releases/tag/v0.0.10-pre.3).** Hardware testing for this build is pending. Build 18 incorporates [selected OpenFayth 1.3.8 changes](UPSTREAM.md#0010-pre-3) and the [new Glass options](PLAYING.md#pre-3-on-ipad). All checks below ran locally without a disc, personal save or running game.

| Check | Result |
| --- | --- |
| Rust workspace | All targets compiled. 714 tests passed. Of 22 normally ignored tests, two synthetic GPU weather tests also passed when run separately. The remaining 20 include benchmarks, private fixtures and one known failure in the older VU1 interpreter. |
| Portable build | The stub workspace compiled. Eight dispatcher tests passed. The same 59 player tests passed in both the library and binary. The opt-in replay executable compiled. |
| Python | Two portable generator checks and seven synthetic replay tests passed. The replay tests drive a fake player, including a failed reload, damaged state, timeout and unexpected cue. |
| iPad components | Eight suites passed covering disc setup, save recovery and recent slots, graphics, controllers, touch, the clock, settings transfer and save folders. All eight also passed with AddressSanitizer and UndefinedBehaviorSanitizer. |
| Interface and package | The iPad property list and arm64 interface passed validation. Clang static analysis of the ten changed iPad components reported no diagnostics. The unsigned portable release configuration built for iPadOS 17 or later. |

### Still to verify on iPad

Run the [hardware checklist](REGRESSION.md#ipad-checks-after-a-change) on a signed copy. Prioritize progress through an in-place update, background saves, recovery, switching folders and Files import or export. Verify controller navigation and contextual touch, playtime, Help, water, shadows, text, display-sized rendering and sound during and after fast-forward. A later private checkpoint run should include the bridge, Ruins, a battle and a save/reload. There are no new gameplay, performance or audio measurements for build 18.

## Pre 2 · Build 17

### Touch controls on an M2 iPad Pro

A developer-signed build updated build 16 in place. The tests used copies of English PAL quick saves, separate settings and a separate memory card. Scripted movement turned the player toward the case. Scripted button events exercised the actual UIKit controls on the iPad.

| Situation | Observation |
| --- | --- |
| Ruins, small room | Facing away from the case left × unlit even while the game showed “Examine”. Turning toward the case lit the ring. A tap examined it. The pickup message lit × again, and dismissing the message cleared the ring. |
| Underwater battle | The ring stayed off during the attack animation. It appeared with the command list. A short × tap chose Attack, and the ring stayed on while choosing a target. |
| Glass | L3 and R3 appeared at the top. The pause panel and graphics preset list opened over play. The touch overlay stayed hidden while Glass was open. |
| Normal relaunch | The installed disc passed verification and the startup panel opened without test inputs. All 35 files in the save and settings backup matched by SHA-256. App preferences were unchanged. |

### Local checks for build 17

- 121 checks passed across 48 local replays of copied game states. They cover facing and distance, held and cleared prompts, dialogue, passive subtitles, menus, combat and transitions.
- The iOS tests passed, including touch layout, resizing, taps, holds and cancellation. The engine suite passed 175 tests and skipped two GPU tests. The portable dispatcher passed eight tests and the player passed 58 in each of its library and executable targets.
- The highlight is advisory. Some scripted objects may behave differently. Keep testing with real finger input, other iPad sizes and later story events. This was a targeted check on one developer-signed iPad. AltStore installation and a full playthrough remain unverified.

## Pre 1 · Build 15

### iPad upgrade

A developer-signed build updated 0.0.9 (build 14) in place on an M2 iPad Pro. It reopened the existing English PAL installation, verified the disc in 2.79 seconds and prepared Metal shaders in 1.15 seconds on that launch. The Glass startup panel opened. Two independent copies of the original save folders and settings matched before the update. After installation and again after launch, every file matched its backup by SHA-256. The app preferences also matched.

This check stopped before Play. It covered an existing installation. Fresh setup through Files, interactive save transfers and physical controller switching on this build still need iPad testing. See the [0.0.9 report](TESTING_009.md) for earlier gameplay checks.

### Local checks

| Area | What passed |
| --- | --- |
| Disc importer | The same Foundation worker used by the app paused an English Europe/Australia PAL copy at 1,105,199,104 bytes. A new worker compared the saved prefix and appended 3,492,970,496 bytes. Verification stopped once. A third worker verified all 4,598,169,600 bytes without the original, committed the private copy, and reopened it offline. The previous installation stayed in place until commit. |
| Abrupt exits | A separate four-process test terminated during copying at 1,610,612,736 bytes and again during verification. The next process installed the complete verified copy without access to the original. The last process rechecked the installation offline. |
| Setup failures | Synthetic files covered a partial block, different content of the same length, wrong size, insufficient capacity, linked files, a read-only copy, a replaced staging file and cancellation immediately before commit. |
| Saves | Using disposable copies and the Rust validator, the latest-save search rejected a one-bit change in a checksummed snapshot, found the correct earlier slot and distinguished an older layout-only file. A recovery copy duplicated to a fresh slot. |
| Transfer | A current 13-slot card and two snapshots moved to a temporary destination. All 39 restored card files and both snapshots matched the sources. An altered snapshot failed import. Separate tests covered an occupied export folder, interrupted batches and a card changing during export. |
| Controllers | Five cycles with virtual Switch Pro, Xbox and DualSense devices on the Mac exercised 15 attachments and 15 removals using SDL 2.32.10. Switch B reached the game, minus opened Glass and Start stayed in the game. Xbox remaps, a second connected pad, held buttons and stick release passed. Preference tests covered opt-in, disabling, switching during edits, cold reload and Revert. |
| Preset names | Compared every built-in preset by identifier against 0.0.9 for integer display limits from 0 through 240 Hz. All 1,205 sets of settings and availability flags matched. All five framing options retained their values. |

The disc and save checks used private local files. No image, save, application container or device identifiers are needed for the repository tests.

## Repeatable checks for Pre 1 and Pre 2

From the root of a clean checkout on a Mac, run **ios/tests/run.sh** for synthetic disc, save, controller and preset fixtures. Run **python3 -B tools/test_portable.py** for the empty build and **cargo test --locked -p ps2-rt --test snapshot_layout** for snapshot validation. Follow [the portable build checks](ON_DEVICE.md#developer-checks) for the interpreter and the player. The player tests run for both its library and executable.

The Foundation fixtures also passed with AddressSanitizer and UndefinedBehaviorSanitizer. Clang static analysis of the changed iPad components completed with no diagnostics. Xcode built signed and unsigned arm64 apps targeting iPadOS 17 and later. The executable code in the main text section matched byte for byte. The two link steps selected equivalent Objective-C message dispatch entries in the linker stubs. The public IPA includes the executable, Info.plist, PkgInfo and license notices. It requires signing.

## Follow-up from Pre 1 and Pre 2

Use an isolated test installation and copies of saves. Keep the playthrough installation intact.

1. Import a local ISO through Files. Pause while copying, close the app, reopen and select the same file. Pause again during verification, remove access to the source and finish the check. Watch the Metal stages and launch offline. Retry with a mismatching image and confirm the last installation can still launch.
2. Check all saves with a damaged copy present. Confirm that Continue offers a specific earlier save and that cancelling leaves the game paused. Export a selection through Files and import it into a separate test installation. Check cold launch, card restore and in-game load.
3. Change controllers while a layout is being edited. Try a Switch controller with a physical keyboard attached, disconnect it, pair another family and return to the Switch. Check the Glass confirmation prompt, touch fallback, rumble, rotation, app switching and held input.
4. Inspect preset title alignment, selected rows and long subtitles at larger text sizes. Exercise the native Files picker with local and cloud providers. Confirm that cancelling an export releases the temporary copies.

A second supported iPad and a full playthrough remain open on the [roadmap](ROADMAP.md).
