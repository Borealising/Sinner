# Sinner • Opening bridge benchmarks

12.9-inch M2 iPad Pro · iPadOS 27.2 · MetalFX Spatial · 2732 × 2048 landscape Retina surface · detailed models

**The 4× test cleared the performance threshold.** With interpolation disabled, both runs at 2048 × 1664 ran at full PAL speed. At this resolution, the original project's [optimized FFX Recomp 0.0.5 benchmark](https://github.com/Borealising/ffx-recomp-ios/blob/ab2e6df45870852f0a29ddd4612b0845dff87703/ios/TESTING.md) recorded 76.1% game speed and 22.8 new pictures/s. Its experimental path recorded 71.7% and 21.5. These are historical measurements. This comparison only covers the opening bridge encounter.

## Expanded 16:10

| Test | Internal pixels | Target | Mean fps | Lowest ½ s | Near target | Speed | RAM MiB | Heat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1080p | 1440 × 1080 | 30 | 29.96 | 28.0 | 47/50 | 100.00% | 301 | Nominal |
| 1080p | 1440 × 1080 | 60 | 59.24 | 54.0 | 45/50 | 100.00% | 302 | Nominal |
| 1080p | 1440 × 1080 | 90 | 88.60 | 80.0 | 45/50 | 100.00% | 301 | Nominal |
| 1080p | 1440 × 1080 | 120 | 88.84 | 78.0 | 0/50 | 100.00% | 301 | Nominal |
| 1440p | 1920 × 1440 | 30 | 29.92 | 28.0 | 48/50 | 100.00% | 301 | Nominal |
| 1440p | 1920 × 1440 | 60 | 59.52 | 56.0 | 48/50 | 100.00% | 300 | Nominal |
| 1440p | 1920 × 1440 | 90 | 88.56 | 80.0 | 44/50 | 100.00% | 301 | Nominal |
| 1440p | 1920 × 1440 | 120 | 89.20 | 80.0 | 0/50 | 100.00% | 301 | Nominal |

The expanded camera keeps the wider horizontal field of view on a 4:3 image. The two rows labeled 1080p and 1440p for each target refer to internal height. All runs used fixed resolution with FSR disabled. The renderer can automatically lower its interpolation rate. Its requested target is an upper bound. These counts record Metal presentation submissions, including interpolated frames. They do not measure physical display refreshes or unique game animation frames.

## Original timing

| Test | Internal pixels | Target | Mean fps | Lowest ½ s | Near target | Speed | RAM MiB | Heat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 2× comparison | 1024 × 832 | Original | 25.00 | 24.0 | 50/50 | 100.00% | 299 | Nominal |
| 4× comparison | 2048 × 1664 | Original | 25.00 | 24.0 | 50/50 | 100.00% | 284 | Nominal |
| 4× repeat | 2048 × 1664 | Original | 25.00 | 24.0 | 50/50 | 100.00% | 289 | Nominal |

These diagnostic sizes match the original project's 2× and 4× scale factors and are separate from the normal menu presets. The 2× run uses expanded 16:10. The 4× runs use 4:3. MetalFX fitted the image to 2731 × 2048. The historical test used 2730 × 2048 on the same size screen.

FFX Recomp's 2× expanded run reached 99.94% game speed and 29.98 presentations/s over 66 seconds. Both builds run at full speed there. The French PAL disc targets about 25 original pictures/s versus about 30 for International. International therefore needs more original frames per second to keep pace. Differences in editions, text rendering, checkpoints, camera timing, warmup and test duration prevent an engine-only comparison. The historical 4× test included first-use stalls across about 24.4 seconds of game time. These results provide no evidence about sustained heat, battery life, audio gaps or the rest of the game.

## Method

1. Install an instrumented build of the OpenFayth iPad 0.0.4 port. Each run used a fresh process and the same isolated French PAL checkpoint at VBlank 33457, with Tidus and Auron at full health. Check both detailed actor loads, landscape surface size and MetalFX input/output in each log.
2. Begin at VBlank 33758 after six seconds of warmup. Press Cross for seven VBlanks every 36 VBlanks. Count successful returns from the renderer's present call over 1250 PAL VBlanks, ending at 35008. Sample every 25 VBlanks. Use an independent monotonic clock. The run order was HD60, QHD60, Match4, HD30, QHD90, HD120, QHD30, HD90, QHD120, Match2 and Match4b. A portrait setup check was excluded.
3. Divide the change in presentations by wall seconds for the mean. Divide 25 game seconds by wall seconds for game speed. The minimum is the lowest rate in any single interval. Near target counts intervals at or above 95% of the selected rate, using 25 for Original. RAM is the highest sampled process resident size. Heat is the highest sampled iPadOS thermal category. The sample export uses 0 for nominal and 1 for fair.
4. Verify 51 boundary samples per test, identical surface size at all boundaries, correct target, both actor identifiers and MetalFX activation. The interpolation phase column counts submissions made at a positive interpolation phase and cannot identify unique pictures.

[Summary CSV](Landscape-results.csv) · [All 561 sampled boundaries](Landscape-samples.csv)
