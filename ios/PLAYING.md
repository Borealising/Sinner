# Playing on iPad with Sinner 0.0.9

After [setup](ON_DEVICE.md), start with **Graphics Presets → Balanced** and leave **Gameplay → Fast-forward** off. Pick **Play** to apply the settings. Press Start at the logos.

Press **Select** to open Glass. On Switch use **−**. On Xbox use **View**. On a DualSense use **Create** and on a DualShock 4 use **Share**. If you prefer touch, tap near the top center of the screen to reveal the pause icon, then tap it. You can still do this with the touch controls hidden.

## Protect your progress

**Use save spheres for long-term progress.** Quick saves capture an exact moment and can depend on the build and disc. Store copies of both outside Sinner before removing the app, changing the signing identity or trying a different build.

| I want to… | In Glass |
| --- | --- |
| Save right now | Pause and choose **Quick Save**. Wait for the saved-slot message before closing the app. |
| Pick up where I left off | Choose **Continue Latest Quick Save** before Play. Check the slot and confirm. If the newest file fails, open **Quick Load** and choose an earlier save. |
| Mark a point to revisit | Open **Quick Load → •••**. Choose **Edit Label**, **Add to Favorites** or **Lock Quick Save**. A lock blocks replacement and removal in Glass. It still allows loading and copying. |
| Play a different route | Choose **Duplicate to New Slot**. The duplicate starts unlocked. |
| Undo a replacement or removal | Open **Quick Load → Recovery**, choose the earlier copy, then **Restore to New Slot**. Recovery retains the copy until you delete it permanently. |
| Go back to the title | **Restart Game** returns to the opening logos. Unsaved progress is lost after confirmation. |

**Quick Load** offers Newest, Oldest, Slot and Favorites. **Show More Saves** reveals older entries. Use **Check File** to verify the file layout and any embedded checksum. Sinner writes a checksum into new iPad snapshots. A legacy snapshot can pass structural checks despite damage inside a block. Only use trusted saves from the same edition. FFX Recomp snapshots are incompatible.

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

## Graphics presets

| Preset | Render setting | Target | Detailed models | Other changes |
| --- | --- | --- | --- | --- |
| Battery Saver | 1× | 30 fps | Off | Original texture filtering |
| Balanced | 2× | 60 fps | On | 4× anisotropic filtering |
| High Detail | 1080p | 60 fps | On | Realistic shadows and 8× filtering |
| Adaptive | Up to 1080p | 60 fps | On | Auto resolution and FSR 1 |
| High Refresh | 2× | 120 or 90 fps | On | Requires a display reporting at least 90 Hz |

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

**Remap Gameplay Buttons** changes what the game receives. Assigning a button swaps it with the previous owner. The icons and shortcuts follow the swap. Select, Start and the D-pad remain reserved. Glass has a separate confirm setting.

- **Test Controller** shows live physical inputs, game actions, trigger levels and both sticks. During the test, press Select or tap Done to leave.
- Adjust the dead zone for drift, select a response curve, swap sticks or invert either Y axis. Choose a trigger threshold for L2 and R2.
- **Pause on disconnect** starts enabled. Touch controls return unless hidden separately. Reconnect, then choose Resume.
- **Controller vibration** starts off. Pick a strength and try **Test Vibration**. Gameplay also needs vibration enabled in the game's Config menu. A controller can accept a request without producing a noticeable pulse.
- **Glass navigation** lets you confirm with the bottom or right button and set the directional repeat speed. These changes apply the next time you open Glass. Choose a separate setup for gameplay.
- **My layouts** stores three controller setups locally. Save, name, replace or clear a layout independently of graphics, touch and shortcuts. Profile storage and save operations take effect immediately. Play and Resume apply pending settings.

The [test report](TESTING_009.md) separates hardware results from virtual input and host checks.
