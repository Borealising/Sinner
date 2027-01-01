# Sinner 0.0.9 · Save recovery, graphics and controller prompts

**Test device** · 12.9-inch M2 iPad Pro, iPadOS 27.2, Metal, English Europe/Australia PAL (SCES_504.90).

[Setup](ON_DEVICE.md) · [Player guide](PLAYING.md) · [Upstream changes](UPSTREAM.md) · [Earlier Luca run](TESTING_008.md)

Development builds of 0.0.9 used isolated settings, temporary copies of saves and scripted input on the iPad. The tests below cover several revisions of build 13. The public build is 14. Test drivers, game data, captures and saves are excluded from the download.

## Progress and recovery

| Check | Result on iPad |
| --- | --- |
| Quick saves | Labeled, favorited, locked, duplicated, replaced, moved to Recovery and restored to a free slot. A lock prevented both removal and replacement. Checked the restored copy and resumed at the original game frame. |
| Thumbnails | On the iPad, isolated file tests exercised frames arriving before and after the save. A failed save left the old thumbnail intact. Late frames from an earlier request were ignored. A locked slot, an existing preview and a file arriving in the selected slot blocked replacement. |
| Startup | Used Continue Latest to return to an open Sphere Grid after relaunch. Loaded older snapshots, saved with 0.0.9 and reopened the new format. Cancelled Restart Game, then confirmed it in two different sessions and reached the logos each time. |
| Damaged files | Rejected a short file, an altered header and a single changed byte 8 MiB into a checksummed save. The last test covered Continue Latest, Check File and Quick Load while playing. A known good copy still loaded. Older saves only have structural checks. |
| Memory card | Used a separate 13-slot card. Verified a legacy backup, a new manual backup, an automatic backup and a backup taken before restore. Restored a full card. Removed one test slot, compared cards and restored that one slot. All 39 files then matched the source. Card restore was unavailable during play. |
| Transfer | Exported and imported a quick save and card backup using local test URLs through the picker handlers. Restored the imported card and resumed the imported quick save. Invalid files were rejected. The interactive Files browser and cloud providers still need hands-on testing. |

## Controller prompts and navigation

These checks used **virtual SDL gamepads on the physical iPad**. The iPad rendered the game and the Glass menu. We inspected game frames from the renderer, including the original and HD text paths.

| Check | Observed |
| --- | --- |
| Sphere Grid | Display Status showed X on Switch, Y on Xbox and the original Triangle on PlayStation. Using the touch controls or disconnecting restored the original Triangle. The next gamepad input restored the matching icon. After remapping, the displayed Switch Y opened the expected panel. |
| Blitzball tutorial | The Square prompt changed to Y on Switch and X on Xbox. The original prompt returned without a controller. |
| Battle | The turn list showed R and ZR on Switch. With Xbox labels a trigger swap changed RT to LT and LT performed the action. Touch brought the original prompts back. |
| Glass | Checked Switch B and Xbox A as the default confirm button, right-side confirm, Back, directional navigation, shortcuts, the live input tester, disconnect pause, reconnect and the top-center touch reveal. Saving and reapplying a controller layout left the graphics profile intact. |
| Vibration | Virtual motors received scaled test pulses at 25% and 50%, then returned to zero. The unavailable-controller path reported no vibration. Physical rumble strength and individual controller drivers still need testing. |

Icons are matched to specific shapes on the supported PAL interface sheets. This leaves unrelated images and text intact. Some prompts can still use fixed artwork. If automatic identification is wrong, select a controller family under **Controller Settings → Button prompts**.

## Graphics and timing

We exercised all five presets, edited and restored profiles across launches, and ran the paused graphics test. Its report contained 17 timing rows. Automatic, On and Off if supported all selected synchronized output on this iPad.

The following short comparisons used the same saved scenes, 2× internal resolution, detailed characters, normal game speed and muted audio. The earlier and later builds differ in their frame pacing. Each row uses one run per build. The clock records submissions immediately after the present call. The display can show fewer frames.

| Scene and cap | First 5 s, earlier → direct cap | Seconds 5–20, earlier → direct cap | Direct cap, 95th percentile interval in seconds 5–20 |
| --- | --- | --- | --- |
| Mi’ihen Highroad, 60 | 46.8 → 60.0 fps | 60.00 → 60.00 fps | 17.80 ms |
| Mi’ihen Highroad, 120 | 64.0 → 119.2 fps | 119.87 → 119.93 fps | 8.55 ms |
| Luca Blitzball, 60 | 47.0 → 60.2 fps | 59.93 → 59.93 fps | 17.51 ms |

The largest change was in the first five seconds after loading. The PAL simulation clock averaged about 50 vertical blanks per second during the later samples. These readings cannot establish sustained frame delivery, heat or battery life.

## Installation and limits

- Interrupted an isolated import and confirmed that the next launch cleared the unfinished copy. Tested cancellation, an empty file and a file with the right length but the wrong digest. Imported the supported image from a local file in 7.4 seconds and prepared the shaders in 1.7 seconds. Reopening the installed copy took about 2.8 seconds plus 29 ms of shader preparation. Storage and caching affect these times.
- A second set of iPad tests ran the graphics profile, controller mapping and file publication checks against temporary fixtures before starting the game. Run the corresponding Foundation tests with `ios/tests/run.sh` on a Mac.
- Mac checks cover the save library, input mapping, graphics profiles, renderer, sound state and the conditional Besaid save sphere correction. The latter used synthetic state. Listening tests and a visual check at Besaid beach remain open.
- This round did not include a full story run, a thermal endurance run, physical keyboard or gamepad verification of the new controls, installation with AltStore or a second iPad. See the [0.1 roadmap](ROADMAP.md) for broader coverage.
