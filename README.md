# Sinner

An experimental iPadOS port of [OpenFayth](https://github.com/mugigi/OpenFayth) for Final Fantasy X. The codename comes from Sin. The app still appears as **OpenFayth** on the iPad.

[Build for iPad](ios/README.md) · [Bridge benchmarks](ios/benchmarks/README.md) · [Upstream guide](OPENFAYTH.md) · [Credits](CREDITS.md)

## Getting started

You need your own supported European PS2 disc image, an Apple silicon Mac with Xcode, and an iPad. Build the game locally. Keep disc images, generated game sources, signed applications, personal saves and raw logs private. The iPad tests used the French PAL edition on a 12.9-inch M2 iPad Pro.

Start with **1440p**, **60 fps**, **16:10** and **Expand vertically**. Turn off FSR 1 to select MetalFX Spatial. Enable Retina output under Controls & Display and detailed character models under Graphics. If a scene slows down, try 1080p or enable Auto resolution. The frame rate setting interpolates motion while preserving game timing.

## Playing and saving

Tap Pause to change graphics, controls, sound or gameplay settings. Quick Save creates a new snapshot. Quick Load can reopen a recent snapshot from startup or during play. Use normal save spheres for long-term progress and keep a separate copy of the card and snapshots outside the app. FFX Recomp snapshots use a different format.

This is a development preview. Short opening-battle tests do not establish full-game compatibility, audio sync or long-session thermal behavior. Other iPads and physical controllers still need testing.

## Origin

Based on [mugigi/OpenFayth at 1bf1b92](https://github.com/mugigi/OpenFayth/tree/1bf1b9267a8c882ab0ef7dd1a02b064d3cd37701). The iPad interface takes design cues from [FFX Recomp for iPad](https://github.com/Borealising/ffx-recomp-ios). See the [license](LICENSE) and [third-party notices](LICENSES). This project is unaffiliated with Square Enix and Sony.
