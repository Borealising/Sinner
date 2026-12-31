# Sinner 0.0.8 · Kilika, Luca and save recovery

**The iPad ran the Kilika trials and both halves of the Luca match from test checkpoints.** The route used a 12.9-inch M2 iPad Pro, iPadOS 27.2 and an English Europe/Australia PAL disc (SCES_504.90). This was an assisted test with breaks between sections. The [complete iPad playthrough](https://github.com/Borealising/Sinner/issues/1) remains open.

[Setup](ON_DEVICE.md) · [Glass controls](README.md#glass-pause-menu) · [Roadmap](ROADMAP.md)

## How to interpret the results

The [0.0.6 run](TESTING_006.md) reached the Great Hall from New Game. Development builds of 0.0.8 added private button playback and diagnostics. The iPad used a separate card, separate snapshots and a separate settings file. The story checks used detailed models, 1080p, 16:10 with vertical expansion and a 60 fps target. Travel and dialogue used up to 4× speed, scene skip and muted sound. These runs measure progression. See the [0.0.7 measurements](TESTING_007.md) for normal-speed performance.

| Environment | What was exercised |
| --- | --- |
| iPad, build 11 with test instrumentation | Resumed the Great Hall checkpoint. Solved the Kilika trial, named Ifrit, returned through the woods and defeated the optional Lord Ochu. Saved at a sphere. The 33 earlier card files still matched and the new slot added three files. Changed equipment and used the Sphere Grid. |
| iPad, after reconnecting | Reloaded the Kilika Woods quick save. Reached the dock, boarded the ship and moved between cabins. |
| Apple silicon Mac, shared portable runtime | Loaded a copy of the iPad card at Kilika Woods from the title. Completed the shipboard Jecht Shot challenge, Luca tutorial and dock battles. Powered the crane with Thunder and defeated Oblitzerator. Played both halves through a loss to the post-match save and reopened it after a cold start. Continued through the stadium attack, Mi’ihen Highroad, the Chocobo Eater cliff fall and the Oldroad to Mushroom Rock Valley. The Mac ran without the iPad interface or frame limit. |
| iPad, Luca replay | Reopened a copy from the locker room, then a separate first-half checkpoint at 00:22. Tried breakthrough, shooting and passing. Reached halftime at 0–0, checked experience and equipped Jecht Shot. Switched to Manual A, passed from Letty to Tidus and used Jecht Shot. The action spent 120 HP and play continued. Wakka returned in the second half. Tried Venom Shot, reached 5:00 tied 1–1, reviewed experience, assigned positions and entered overtime. After a pass from Jassu, Wakka broke through two defenders and scored with Venom Shot. The game reached the victory scene. |
| iPad, in-game save | Wrote After the Finals to slot 13. Verified all 36 earlier files were unchanged and three files were added. Started a fresh process without a snapshot, chose Load at the title and reopened slot 13 into the next underwater scene. |
| Physical Switch controller, build 11 | B stayed in the game. Minus opened Glass. The build also includes the fullscreen fix and the hidden top-center pause button. |

## Quick Load in build 12

A damaged snapshot could pass the short header check and fail after the active session had already ended. The iPad now reads a bounded file, checks the header, memory dimensions and block structure, then restores from the same bytes. A file removed or replaced after selection cannot change that buffer.

- On the Mac, the new reader accepted 52 intact test files, including previous iPad saves and the Luca checkpoints. It rejected 12 separately modified copies of a halftime snapshot. The source file remained identical.
- Game-free tests cover invalid lengths, wrong block labels and order, a missing or nonempty terminator, trailing data, changes after opening a file and restoration from memory. A separate test checks the sound timeline after Quick Load.
- These checks cannot detect every change inside the payload. Use trusted snapshots made with the same disc and compatible build. Keep a separate copy of your memory card.

## Limits

The full story, an uninterrupted run from kickoff, a second iPad and AltStore installation or renewal remain unverified. The test inputs and checkpoints are private. The release contains no game assets or saves.
