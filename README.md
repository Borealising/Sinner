# Sinner

An experimental iPadOS port of [OpenFayth](https://github.com/mugigi/OpenFayth) for Final Fantasy X. The codename comes from Sin. The app still appears as **OpenFayth** on the iPad.

**0.0.5 · Development preview** · [Build for iPad](ios/README.md) · [Roadmap](ios/ROADMAP.md) · [0.1 milestone](https://github.com/Borealising/Sinner/milestone/1) · [Bridge benchmarks](ios/benchmarks/README.md) · [Upstream guide](OPENFAYTH.md) · [Credits](CREDITS.md)

**English PAL model fix** · Build from `main` for detailed character models on SCES_504.90. The original 0.0.5 tag can fall back to standard models even with the option enabled. [Update in place](ios/README.md#local-build) using the same signing team and bundle ID.

## Getting started

You need your own supported European PS2 disc image, an Apple silicon Mac with Xcode, and an iPad. Build the game locally. Keep disc images, generated game sources, signed applications, personal saves and raw logs private. English PAL (Europe/Australia) and French PAL have been tested on a 12.9-inch M2 iPad Pro. See [tested sections](ios/ROADMAP.md#tested-so-far) for the limits of each test.

Start with **1440p**, **60 fps**, **16:10** and **Expand vertically**. Turn off FSR 1 to select MetalFX Spatial. Enable Retina output under Controls & Display and detailed character models under Graphics. If a scene slows down, try 1080p or enable Auto resolution. The frame rate setting interpolates motion while preserving game timing.

## What to try in 0.0.5

Fresh settings prefer English when available. Try Original, HD (Cabin) or HD Slim (Barlow Condensed) text. With a replacement font and MetalFX Spatial, **Native text (Beta)** redraws supported interface layers at output resolution. [Language and text setup](ios/README.md#text-and-language-in-005) explains the disc requirements.

For [0.1](ios/ROADMAP.md), players should be able to [build the game and shaders entirely on iPad](https://github.com/Borealising/Sinner/issues/9) from their own English Europe/Australia PAL image, then finish the story with selectable 1× and 2× rendering. **0.0.5 still requires a Mac.** The [next preview](https://github.com/Borealising/Sinner/issues/8) focuses on saves through Besaid, controls through Luca and performance in the opening battles.

## Playing and saving

Tap Pause to change graphics, controls, sound or gameplay settings. Quick Save creates a new snapshot. Quick Load can reopen a recent snapshot from startup or during play. Use normal save spheres for long-term progress and keep a separate copy of the card and snapshots outside the app. FFX Recomp snapshots use a different format.

This is a development preview. Short opening-battle tests do not establish full-game compatibility, audio sync or long-session thermal behavior. Other iPads and physical controllers still need testing.

## Origin

Based on [mugigi/OpenFayth at 1bf1b92](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701). The iPad interface takes design cues from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios). See the [license](LICENSE) and [third-party notices](LICENSES). This project is unaffiliated with Square Enix and Sony.
