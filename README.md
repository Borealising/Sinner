# Sinner

Sinner is an experimental iPadOS port of [OpenFayth](https://github.com/mugigi/OpenFayth) for Final Fantasy X. The name comes from Sin.

**[Try 0.0.10 Pre 3 for iPad](https://github.com/Borealising/Sinner/releases/download/v0.0.10-pre.3/Sinner-0.0.10-pre.3-iPadOS.ipa)** · [Release notes](https://github.com/Borealising/Sinner/releases/tag/v0.0.10-pre.3) · [SHA-256](https://github.com/Borealising/Sinner/releases/download/v0.0.10-pre.3/Sinner-0.0.10-pre.3-iPadOS.ipa.sha256) · [Test results](ios/TESTING_DEV.md#pre-3--build-18)

**Build 18** adds recent quick saves, separate playthrough folders, a play clock and settings transfer through Files. [Selected OpenFayth 1.3.8 changes](ios/UPSTREAM.md#0010-pre-3) include in-game Help, display-sized rendering, custom fonts and fast-forward audio controls. [Using the new options](ios/PLAYING.md#pre-3-on-ipad)

**Testing status** · The unsigned build passed [automated checks](ios/REGRESSION.md). It still needs testing on a physical iPad. [Back up your progress](ios/ON_DEVICE.md#before-updating-or-reinstalling) before trying the preview.

**[Stable 0.0.9 iPad IPA](https://github.com/Borealising/Sinner/releases/download/v0.0.9/Sinner-0.0.9-iPadOS.ipa)** · [Release notes](https://github.com/Borealising/Sinner/releases/tag/v0.0.9) · [SHA-256](https://github.com/Borealising/Sinner/releases/download/v0.0.9/Sinner-0.0.9-iPadOS.ipa.sha256) · [Setup and signing](https://github.com/Borealising/Sinner/blob/v0.0.9/ios/ON_DEVICE.md)

**Before installing** · iPadOS 17 or later. Sign the IPA and select your own English Europe/Australia PAL PS2 disc image (`SCES_504.90`) in Files. Reserve at least 4.6 GB beyond the original image, plus space for the app, caches and saves. [Setup and backup guide](ios/ON_DEVICE.md)

<p align="center">
  <img src="https://raw.githubusercontent.com/Borealising/Sinner/0c0198254660b6b1c969f5407e647d35c17e10c3/sin.svg" width="82%" alt="Sin in ASCII, armored fins spread and tail trailing behind" />
</p>

## iPad screenshots

Captured on an M2 iPad Pro running **0.0.10 Pre 2**. The blue ring on **×** appears when Sinner detects an action. You can still tap × when the ring is off. **L3** and **R3** sit at the top beside the shoulder buttons.

| Examine available | After collecting the item |
| --- | --- |
| ![A blue ring highlights the × button while facing the case in the Ruins](https://github.com/user-attachments/assets/25879df1-ad93-48a6-85b4-b395423dff68?raw=true) | ![The same × button returns to normal after the item is collected](https://github.com/user-attachments/assets/f04ea74a-fe81-4be9-a58b-eecf5503db82?raw=true) |
| **Glass pause menu** | **Graphics presets** |
| ![Glass shows quick saves, controls and display settings over the paused game](https://github.com/user-attachments/assets/da9c98c3-036f-4cf7-b0f0-cf3cf7940453?raw=true) | ![The preset list shows frame rate, resolution and framing options on iPad](https://github.com/user-attachments/assets/5ca94cca-dead-4282-9213-436ee85cf7b4?raw=true) |

## Stable release

**0.0.9 adds save recovery, graphics presets and automatic controller prompts.** [See how to use them](ios/PLAYING.md) or read the [M2 iPad Pro tests](ios/TESTING_009.md).

- Protect quick saves with a lock, restore a previous copy, or export progress to Files. Restore a single in-game slot or an entire card before Play.
- Pick a graphics preset and save three setups. **Balanced** is a good first choice on an M2 iPad Pro. It targets 60 fps at 2× with detailed character models.
- [In-game prompts](ios/PLAYING.md#controller-settings) and Glass follow the active controller. Touch controls restore the original PS2 icons. Remap buttons, adjust sticks, test vibration and save three layouts.
- Press **Select** to pause or resume. On a Switch controller, use **−**. **B** stays available in the game. On the touchscreen, tap near the top center to reveal the pause button, then tap it to open Glass.

The **unsigned IPA** targets arm64 iPads with iPadOS 17 or later. It needs signing before installation. We tested a developer-signed build on one M2 iPad Pro. Installation through AltStore Classic remains unverified.

[Selected OpenFayth 1.3.7 changes](ios/UPSTREAM.md) bring faster startup, a direct frame cap, a fix for audio dropping out after scenes, and changes to the Sphere Grid, water, battle HUD and distant actors. Earlier [0.0.8](ios/TESTING_008.md) and [0.0.7](ios/TESTING_007.md) reports cover Luca, shortcuts and sustained rendering.

## Getting started

The **portable** build lets you prepare the game on your iPad. You need a signed installation of Sinner and your own uncompressed **English Europe/Australia PAL** disc image (SCES_504.90). This build checks for one exact disc revision. It contains the engine, importer and shader sources. No game files are included.

1. Open Sinner and choose your ISO in Files. If you updated the earlier app in place, you can also choose **Import existing game.iso**.
2. Keep the app open while it verifies the disc. Sinner prepares the program in memory and builds the Metal pipelines on your iPad. Keep your original image and a separate save backup.
3. Tap **Play**, wait for the opening logos and press Start to reach the title screen. Choose **New Game** or **Load**.

[Building the empty app from source](ios/ON_DEVICE.md#building-the-empty-app) requires a Mac with Xcode. Independent setup and recovery on another iPad remain a [0.1 goal](https://github.com/Borealising/Sinner/issues/9). Keep disc images, generated programs, signed apps, saves and raw logs private.

## Graphics and text

In Glass choose **Internal resolution** for **1× Original**, **2×** or **Height preset**. At 4:3 or with **Expand vertically**, 1× uses 512 × 416 and 2× uses 1024 × 832. The [render size table](ios/README.md#graphics-in-007) also covers 16:10 and 16:9.

Height presets support Auto resolution and FSR 1. Turn FSR 1 off to use MetalFX Spatial. **Retina output** under Controls & Display changes the display resolution. **Frame rate** caps interpolated motion while keeping normal game timing. VSync follows the display modes available on the device. To prevent accidental speed changes, set **Gameplay → Fast-forward** to **Off**.

Fresh settings prefer English when available. Try Original, HD (Cabin) or HD Slim (Barlow Condensed) text. With a replacement font and MetalFX Spatial, **Native text (Beta)** redraws supported interface layers at output resolution. [Language and text setup](ios/README.md#text-and-language-in-005) explains the disc requirements.

## Playing and saving

Use the D-pad or left stick in Glass to change graphics, controls, sound or gameplay settings. The highlighted control follows your selection. Choose **Resume** to apply changes. If you hear gaps, turn on **Audio & Language → Extra audio buffering**.

**Quick Save** creates a new snapshot. Open **Quick Load → •••** to manage it. **Memory Card & Backups** manages in-game saves separately. Export both kinds to a location outside Sinner before changing signing methods or removing the app. Use normal save spheres for long-term progress and keep a separate copy of the card and snapshots outside the app. FFX Recomp snapshots use a different format.

The [0.0.8 test report](ios/TESTING_008.md) covers the Kilika trials, the required Blitzball match in Luca and Quick Load checks. Development builds used scripted inputs and separate saves. The [0.1 roadmap](ios/ROADMAP.md) tracks the full iPad playthrough and installation checks still ahead.

## Roadmap to 1.0

The current build supports **FFX on iPad**. [0.1](ios/ROADMAP.md#release-checks) focuses on completing the story and verifying setup and recovery on a second iPad.

| Target | Planned milestone |
| --- | --- |
| **0.2** | Play FFX from start to finish on iPhone and iPad. |
| **0.3** | Add *Eternal Calm* as an optional follow-up to FFX. |
| **0.4** | Refine the experience and move saves between devices. Investigate HD Remaster save compatibility. |
| **0.5** | Begin work on *FFX-2 International* and share Sinner’s controls, graphics and save tools. |
| **0.6–0.8** | Integrate FFX-2, verify the story and branching missions, then test *Last Mission* and supported extras. |
| **0.9** | Launch either game or its bonus content from a dedicated title selector. |
| **1.0** | **Sinner Definitive Edition** with both games and supported extras on iOS and iPadOS. |

[Full roadmap and completion criteria](ios/ROADMAP.md#beyond-01) · [GitHub milestones](https://github.com/Borealising/Sinner/milestones)

## Origin

[Roadmap](ios/ROADMAP.md) · [Regression tests](ios/REGRESSION.md) · [Earlier bridge benchmarks](ios/benchmarks/README.md) · [Upstream changes](ios/UPSTREAM.md) · [Credits](CREDITS.md) · [Original Mac translation path](ios/README.md#local-build)

Based on [mugigi/OpenFayth at 1bf1b92](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701) with [selected updates through 1.3.8](ios/UPSTREAM.md). The iPad interface takes design cues from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios). See the [license](LICENSE) and [third-party notices](LICENSES). This project is unaffiliated with Square Enix and Sony.
