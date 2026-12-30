# Sinner

Sinner is an experimental iPadOS port of [OpenFayth](https://github.com/mugigi/OpenFayth) for Final Fantasy X. The name comes from Sin.

**0.0.6 · Development branch** · [Set up on iPad](ios/ON_DEVICE.md) · [Build the app](ios/README.md) · [Roadmap](ios/ROADMAP.md) · [Bridge benchmarks](ios/benchmarks/README.md) · [Upstream changes](ios/UPSTREAM.md) · [Credits](CREDITS.md)

## Getting started

The **portable** build lets you prepare the game on your iPad. You need a signed installation of Sinner and your own uncompressed **English Europe/Australia PAL** disc image (SCES_504.90). This build checks for one exact disc revision. It contains the engine, importer and shader sources. No game files are included.

1. Open Sinner and choose your ISO in Files. If you updated the earlier app in place, you can also choose **Import existing game.iso**.
2. Keep the app open while it verifies the disc. Sinner prepares the program in memory and builds the Metal pipelines on your iPad. Keep your original image and a separate save backup.
3. Tap **Play**, wait for the opening logos and press Start to reach the title screen. Choose **New Game** or **Load**.

[Setup and signing](ios/ON_DEVICE.md) explains storage, supported hardware and the local build commands. Developers still need a Mac with Xcode to create and sign the empty app using this workflow. Independent installation without a Mac is a [0.1 goal](https://github.com/Borealising/Sinner/issues/9). The [0.0.5 preview](https://github.com/Borealising/Sinner/releases/tag/v0.0.5) and [original Mac translation path](ios/README.md#local-build) are separate. Keep all disc images, generated programs, signed apps, saves and raw logs private.

## Graphics and text

Start with **1440p**, **60 fps**, **16:10** and **Expand vertically**. Turn off FSR 1 to select MetalFX Spatial. Enable Retina output under Controls & Display and detailed character models under Graphics. If a scene slows down, try 1080p or enable Auto resolution. The frame rate setting interpolates motion while preserving game timing.

Fresh settings prefer English when available. Try Original, HD (Cabin) or HD Slim (Barlow Condensed) text. With a replacement font and MetalFX Spatial, **Native text (Beta)** redraws supported interface layers at output resolution. [Language and text setup](ios/README.md#text-and-language-in-005) explains the disc requirements.

## Playing and saving

Tap Pause to change graphics, controls, sound or gameplay settings. Quick Save creates a new snapshot. Quick Load can reopen a recent snapshot from startup or during play. Use normal save spheres for long-term progress and keep a separate copy of the card and snapshots outside the app. FFX Recomp snapshots use a different format.

The [0.0.6 test plan](https://github.com/Borealising/Sinner/issues/8) covers saves through Besaid, the required Blitzball match in Luca and the opening battles. See [iPad test results](ios/ROADMAP.md#tested-so-far) for the limits of current testing. This branch is in development. Complete story progression, audio sync and long-session performance remain open.

## Origin

Based on [mugigi/OpenFayth at 1bf1b92](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701) with [selected updates through 1.3.5](ios/UPSTREAM.md). The iPad interface takes design cues from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios). See the [license](LICENSE) and [third-party notices](LICENSES). This project is unaffiliated with Square Enix and Sony.
