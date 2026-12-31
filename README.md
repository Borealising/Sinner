# Sinner

Sinner is an experimental iPadOS port of [OpenFayth](https://github.com/mugigi/OpenFayth) for Final Fantasy X. The name comes from Sin.

**[Download the 0.0.8 Pre 3 iPad IPA](https://github.com/Borealising/Sinner/releases/download/v0.0.8-pre.3/Sinner-0.0.8-pre.3-iPadOS.ipa)** · [Release notes](https://github.com/Borealising/Sinner/releases/tag/v0.0.8-pre.3) · [SHA-256](https://github.com/Borealising/Sinner/releases/download/v0.0.8-pre.3/Sinner-0.0.8-pre.3-iPadOS.ipa.sha256) · [Setup and signing](https://github.com/Borealising/Sinner/blob/v0.0.8-pre.3/ios/ON_DEVICE.md)

**Pre 3 brings controller navigation to the [Glass pause menu](ios/README.md#glass-pause-menu).** Press **Select** to pause or resume. On a Nintendo Switch controller, use **−**. **B** stays available during play. On the touchscreen, tap near the top center to reveal the pause button, then tap it to open Glass.

The **unsigned preview** targets arm64 iPads with iPadOS 17 or later. It needs signing before installation. We tested a developer-signed build on one M2 iPad Pro. Installation through AltStore Classic remains unverified.

Pre 3 includes the Pre 2 landscape fullscreen fix and [selected OpenFayth 1.3.6 changes](ios/UPSTREAM.md) from Pre 1. It fixes Auron’s battle pose with detailed models and reduces work for realistic shadows. Set up [button shortcuts and optional cheats](ios/README.md#button-shortcuts-and-optional-cheats) in the pause panel. Back up your saves before testing.

[0.0.7](https://github.com/Borealising/Sinner/releases/tag/v0.0.7) added fixed 1× and 2× render sizes, recovery from unsupported graphics settings, smoother 60 fps timing, adaptive audio buffering and a Quick Load audio fix. See the [iPad test results](ios/TESTING_007.md) and [0.0.6 playthrough](ios/TESTING_006.md).

## Getting started

The **portable** build lets you prepare the game on your iPad. You need a signed installation of Sinner and your own uncompressed **English Europe/Australia PAL** disc image (SCES_504.90). This build checks for one exact disc revision. It contains the engine, importer and shader sources. No game files are included.

1. Open Sinner and choose your ISO in Files. If you updated the earlier app in place, you can also choose **Import existing game.iso**.
2. Keep the app open while it verifies the disc. Sinner prepares the program in memory and builds the Metal pipelines on your iPad. Keep your original image and a separate save backup.
3. Tap **Play**, wait for the opening logos and press Start to reach the title screen. Choose **New Game** or **Load**.

[Building the empty app from source](ios/ON_DEVICE.md#building-the-empty-app) requires a Mac with Xcode. Independent setup and recovery on another iPad remain a [0.1 goal](https://github.com/Borealising/Sinner/issues/9). Keep disc images, generated programs, signed apps, saves and raw logs private.

## Graphics and text

Choose **Graphics → Internal resolution** for **1× Original**, **2×** or **Height preset**. At 4:3 or with **Expand vertically**, 1× uses 512 × 416 and 2× uses 1024 × 832. The [render size table](ios/README.md#graphics-in-007) also covers 16:10 and 16:9.

Height presets support Auto resolution and FSR 1. Turn FSR 1 off to use MetalFX Spatial. **Retina output** under Controls & Display changes the display resolution. **Frame rate** interpolates motion while keeping normal game timing. To prevent accidental speed changes, set **Gameplay → Fast-forward** to **Off**.

Fresh settings prefer English when available. Try Original, HD (Cabin) or HD Slim (Barlow Condensed) text. With a replacement font and MetalFX Spatial, **Native text (Beta)** redraws supported interface layers at output resolution. [Language and text setup](ios/README.md#text-and-language-in-005) explains the disc requirements.

## Playing and saving

Use the D-pad or left stick in Glass to change graphics, controls, sound or gameplay settings. The highlighted control follows your selection. Choose **Resume** to apply changes. If you hear gaps, turn on **Audio & Language → Extra audio buffering**.

Quick Save creates a new snapshot. Quick Load can reopen a recent snapshot from startup or during play. Use normal save spheres for long-term progress and keep a separate copy of the card and snapshots outside the app. FFX Recomp snapshots use a different format.

On a 12.9-inch M2 iPad Pro, [the 0.0.6 playthrough](ios/TESTING_006.md) reached the **Great Hall in Kilika Temple** from New Game. Saves reopened after in-place updates. Luca, the Blitzball tournament and the rest of the story remain untested. See the [roadmap](ios/ROADMAP.md) for the 0.0.8 story test and remaining 0.1 checks.

## Origin

[Roadmap](ios/ROADMAP.md) · [Earlier bridge benchmarks](ios/benchmarks/README.md) · [Upstream changes](ios/UPSTREAM.md) · [Credits](CREDITS.md) · [Original Mac translation path](ios/README.md#local-build)

Based on [mugigi/OpenFayth at 1bf1b92](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701) with [selected updates through 1.3.6](ios/UPSTREAM.md). The iPad interface takes design cues from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios). See the [license](LICENSE) and [third-party notices](LICENSES). This project is unaffiliated with Square Enix and Sony.
