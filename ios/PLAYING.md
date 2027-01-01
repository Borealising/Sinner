# Playing on iPad with Sinner

The stable download is [0.0.9](https://github.com/Borealising/Sinner/releases/tag/v0.0.9). Sections marked **development build** apply to [0.0.10 Pre 3, build 18](https://github.com/Borealising/Sinner/releases/tag/v0.0.10-pre.3). See the [testing notes](TESTING_DEV.md) for verified results and remaining checks.

After [setup](ON_DEVICE.md), start with **Graphics Presets → Balanced** and leave **Gameplay → Fast-forward** off. Pick **Play** to apply the settings. Press Start at the logos.

Press **Select** to open Glass. On Switch use **−**. On Xbox use **View**. On a DualSense use **Create** and on a DualShock 4 use **Share**. If you prefer touch, tap near the top center of the screen to reveal the pause icon, then tap it. You can still do this with the touch controls hidden.

### Touch controls

In the **development build**, tap **×** at the bottom of the right-hand button group to confirm. A blue ring and a larger white × appear when Sinner detects an action. The button stays in the same place and always responds to touch. Some scripted interactions may have no highlight.

- **Examine or talk** · Move close and face the object or person. In the small room in the Ruins, turn toward the open case on the left. The blue symbol beside the word “Examine” is a game hint. Tap the separate × above it.
- **Dialogue and battles** · Tap when a message waits for you, or to confirm a choice, command or target. The ring fades as play resumes.
- **Cutscenes** · With **Gameplay → Hold × to skip cutscenes** enabled, hold × for one second to skip a supported scene. Timed subtitles alone do not light the button.

**L3** and **R3** sit beside L1 and R1 at the top. You can also double-tap and hold either stick. The middle of the top edge stays clear for Pause.

## Pre 3 on iPad

These options are new in **build 18**. [Back up your progress](ON_DEVICE.md#before-updating-or-reinstalling) before trying them.

- **Playtime** appears above Play or Resume. Session covers the current launch. Total covers all playthrough folders on this installation. The clock skips startup, the title, pauses, Glass and time in the background. The total is saved about every 30 seconds during play and on pause.
- **Recent Quick Saves** shows up to three recent slots in the active folder, with a check and confirmation before loading. Choose **All Quick Saves** to browse older slots.
- **Memory Card & Backups → Save Folder → New Playthrough Folder** prepares a separate empty card, quick save list, recovery area and backups. Finish saving and close Sinner fully. The change takes effect when the app next launches. **Restart Game** inside Glass keeps the current folder. Choose **Original folder** and relaunch to return. Sinner never moves or merges existing saves.
- **Transfer Settings → Export to Files** writes your current edits to `Sinner-Settings.json`. **Import from Files** lets you review a draft. Choose **Revert** to discard it. **Play** and **Resume** apply it. Graphics, audio, language, touch, shortcuts and controller layouts travel with the file. Saves, folder selection, playtime, named presets, font files, backup choices and update preferences stay local. Missing features or language data use available alternatives.
- Under **Internal resolution**, choose **Height preset → Render height**. **Display** uses the screen and current framing. **2× display** doubles that height when supported. These options differ from the original 1× and 2× render sizes. High resolutions use more memory. Start with **Balanced**.
- To use **My Font**, put your own `font.ttf` or `font.otf` in the Sinner folder in Files. For separate digits, add `font-numbers.ttf` or `font-numbers.otf`. Use regular files up to 32 MiB each, reopen Sinner and choose the new typeface.
- **Gameplay → Keep music at normal speed** and **Mute voices and effects** apply only during fast-forward. Turn fast-forward off for normal playback.

**Before switching installations**, close Sinner and copy the original **states**, **memcard0**, **Card Backups** and the entire **Save Folders** directory to a safe location outside Sinner. In-app save exports cover the active folder. Never rename the active folder. If a selected folder goes missing, restore it in Files and retry or explicitly return to the original folder.

## Protect your progress

**Use save spheres for long-term progress.** Quick saves capture an exact moment and can depend on the build and disc. Store copies of both outside Sinner before removing the app, changing the signing identity or trying a different build.

| I want to… | In Glass |
| --- | --- |
| Save right now | Pause and choose **Quick Save**. Wait for the saved-slot message before closing the app. |
| Pick up where I left off | Choose **Continue Latest Quick Save** before Play. Check the slot and confirm. In 0.0.9, open **Quick Load** to choose an earlier save if the newest file fails. |
| Mark a point to revisit | Open **Quick Load → •••**. Choose **Edit Label**, **Add to Favorites** or **Lock Quick Save**. A lock blocks replacement and removal in Glass. It still allows loading and copying. |
| Play a different route | Choose **Duplicate to New Slot**. The duplicate starts unlocked. |
| Undo a replacement or removal | Open **Quick Load → Recovery**, choose the earlier copy, then **Restore to New Slot**. Recovery retains the copy until you delete it permanently. |
| Go back to the title | **Restart Game** returns to the opening logos. Unsaved progress is lost after confirmation. |

**Quick Load** offers Newest, Oldest, Slot and Favorites. **Show More Saves** reveals older entries. Use **Check File** to verify the file layout and any embedded checksum. Sinner writes a checksum into new iPad snapshots. A legacy snapshot can pass structural checks despite damage inside a block. Only use trusted saves from the same edition. FFX Recomp snapshots are incompatible.

### Checking saves in the development build

Select **Check All Saves** in **Quick Load** or **Memory Card & Backups**. The report covers live quick saves, recovery copies, the current card and card backups. Entries that need review appear first. A checksum checks the saved bytes. A layout check only covers structure and expected sizes. Neither guarantees that the game will resume correctly. You can stop between files with **Cancel Check**, Back or Select.

**Continue Latest Quick Save** on the startup panel checks the newest slot first. If it fails, Sinner offers the first earlier slot that passes. Check the number and date before confirming. Nothing loads automatically. Choosing a specific slot in **Quick Load** still checks only that slot.

### Memory cards

Open **Memory Card & Backups**. If the card is busy, resume and let the in-game operation finish. **Back Up Memory Card** makes a verified copy of the current card. You can also enable **Automatic backups**. After Play or Resume, the next launch or pause checks the idle card for changes. Sinner keeps the three latest verified automatic copies. Manual and pre-restore backups are separate.

To recover after a mistake, reopen Sinner and stop at the startup panel. Select a dated backup and use **Verify Backup**. Older backups have a layout and size check only.

- **Compare & Restore One Slot** shows identical, missing and different saves. Choose **Add** or **Replace** at the original slot number. Your other slots stay current. The live card must have a recognized layout or be empty.
- **Restore Memory Card** replaces the whole card. Sinner keeps the previous nonempty folder in **Card Backups**. A damaged previous folder can require inspection in Files.
- Choose **Play** and load the restored save from the game's title screen. A quick save resumes its own game state.

### Move saves with Files

| Progress | Export | Import |
| --- | --- | --- |
| A whole card | Open a dated backup and choose **Export Backup to Files**. Keep the `.sinnercard` file. | **Import Card Backup** adds a separate backup. Review it, then restore a slot or the card before Play. |
| A quick save | Open **Quick Load → ••• → Export to Files**. Keep the `.ffxsnap` file. | **Import Quick Save** checks the file and allocates a new number. Labels, locks, favorites and previews stay on the source iPad. |

Choose a destination outside the Sinner folder. Deleting Sinner can also delete its internal backups. To preserve all local metadata, copy **memcard0**, **states** and **Card Backups** in Files while the app is closed. Keep snapshots and logs private.

### Moving several saves in the development build

1. In **Quick Load** or **Memory Card & Backups**, choose **Export Saves to Files**. Select the **Current Memory Card**, quick saves or both. **All**, **Favorites** and **None** affect only the quick saves. You can also select individual slots.
2. Choose **Export Selected to Files**. Allow storage for the copies. If any selected file fails, review it and try again with the files you want. Files opens after Sinner checks the entire selection.
3. Choose a folder outside Sinner. Check the destination before removing the app. The card is one `.sinnercard` file. Each quick save is a separate `.ffxsnap`. Labels, locks, favorites and previews stay on the source device.
4. On the destination, **Import Quick Saves** accepts multiple snapshots. Each readable file gets a new slot. **Stop After This File** keeps finished imports. The summary counts imported, failed and skipped files. Select the card separately with **Import Card Backup** and review it before restoring.

## Graphics presets

| Preset | Render setting | Target | Detailed models | Other changes |
| --- | --- | --- | --- | --- |
| Battery Saver | 1× | 30 fps | Off | Original texture filtering |
| Balanced | 2× | 60 fps | On | 4× anisotropic filtering |
| Adaptive | Up to 1080p | 60 fps | On | Auto resolution and FSR 1 |
| Quality (High Detail in 0.0.9) | 1080p | 60 fps | On | Realistic shadows and 8× filtering |
| High Refresh | 2× | 120 or 90 fps | On | Requires a display reporting at least 90 Hz |

In the **development build**, preset subtitles start with the target frame rate and render size. Standard and expanded framing choices sit together under each aspect ratio. The same presets still apply the same settings.

Presets leave your framing, text, language, input and game speed alone. **Framing** offers original 4:3 and two views each for 16:10 and 16:9. Expanded views show more above and below. Some scripted shots can reveal gaps. Save up to three setups under **My profiles**. **Revert Graphics Edits** restores the graphics you had when you opened Glass.

The frame cap controls interpolation. Some scenes have fewer frames available. **VSync** is a separate display request. Automatic uses synchronization at 30 and 60 fps. A device can keep sync on when you choose **Off if supported**. Look at **Active output** while paused.

**Graphics → Run Graphics Test** tests the paused scene with your active settings. Resume first if you edited them. The latest completed test writes **speed_test.txt** to Sinner in Files. Compare the same place and camera between tests. This measures offscreen rendering and excludes game logic and display timing.

## Controller settings

Leave **Controls & Display → Controller Settings → Button prompts** on **Automatic**. Glass and supported in-game icons follow the active controller. If a controller reports the wrong family, select PlayStation, Switch or Xbox. You can preview the mapping in Controller Settings. Choose **Play** or **Resume** to apply it.

| Action with default controls | Touch or no controller | Switch | Xbox | PlayStation |
| --- | --- | --- | --- | --- |
| Confirm in English PAL | Cross | B | A | Cross |
| Cancel | Circle | A | B | Circle |
| Display Status in the Sphere Grid | Triangle | X | Y | Triangle |
| Action Commands in the Blitzball tutorial | Square | Y | X | Square |
| Step through turns in battle | R1 / R2 | R / ZR | RB / RT | R1 / R2 |

Use an on-screen game button or the touch stick to return to the original PS2 prompts. Press a controller button or move a stick to switch back. Disconnecting the controller also restores the original icons. The touchscreen keeps the PS2 layout. Printed text, videos and some scene-specific artwork can still show the original directions. For the game's own Select command, use touch Select or the space bar.

In the **development build**, connect a recognized controller and open **Controller Settings**. Turn on **Separate Switch layout**, **Separate Xbox layout** or **Separate PlayStation layout** before making changes. The first time, Sinner starts with a copy of your shared layout. **Play** or **Resume** saves your changes. Connecting a different controller while editing keeps each draft. **Revert** discards the pending changes for all families.

Controllers in the same family use the same separate settings. Turn the switch off to use shared settings again. Turning it back on restores that family’s settings. Unrecognized controllers use the shared layout. Choosing button prompts manually only changes the artwork. Release held controls after reconnecting.

**Remap Gameplay Buttons** changes what the game receives. Assigning a button swaps it with the previous owner. The icons and shortcuts follow the swap. Select, Start and the D-pad remain reserved. Glass has a separate confirm setting.

- **Test Controller** shows live physical inputs, game actions, trigger levels and both sticks. During the test, press Select or tap Done to leave.
- Adjust the dead zone for drift, select a response curve, swap sticks or invert either Y axis. Choose a trigger threshold for L2 and R2.
- **Pause on disconnect** starts enabled. Touch controls return unless hidden separately. Reconnect, then choose Resume.
- **Controller vibration** starts off. Pick a strength and try **Test Vibration**. Gameplay also needs vibration enabled in the game's Config menu. A controller can accept a request without producing a noticeable pulse.
- **Glass navigation** lets you confirm with the bottom or right button and set the directional repeat speed. These changes apply the next time you open Glass. Choose a separate setup for gameplay.
- **My layouts** stores three controller setups locally. Save, name, replace or clear a layout independently of graphics, touch and shortcuts. Profile storage and save operations take effect immediately. Play and Resume apply pending settings.

The [test report](TESTING_009.md) separates hardware results from virtual input and host checks.
