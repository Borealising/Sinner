# Sinner 0.0.7 · iPad preview checks

**Device** · 12.9-inch M2 iPad Pro, iPadOS 27.2, English Europe/Australia PAL SCES_504.90. The portable app verified the installed image and prepared its game and Metal pipelines on the device. Measurements used a private instrumented build. No game data, controller traces or device logs are needed to read these results.

[Set up on iPad](ON_DEVICE.md) · [Graphics settings](README.md#graphics-in-007) · [OpenFayth changes](UPSTREAM.md) · [Roadmap](ROADMAP.md)

## Scope

The performance route uses copies of earlier checkpoints from the [0.0.6 playthrough](TESTING_006.md). Kilika Temple’s Great Hall remains the last story checkpoint. The Kilika trials, Luca and both halves of Blitzball belong to the 0.0.8 playthrough.

## Render size and recovery

- The iPad rendered 512 × 416, 614 × 416 and 684 × 416 in 4:3, 16:10 and 16:9. With **2×** selected, both dimensions doubled in each view. Expanded 16:10 retained the wider camera on a 512 × 416 or 1024 × 832 surface. [Graphics controls](README.md#graphics-in-007) explains the sizes.
- Programmatic UIKit events exercised the two fixed scales, the preset picker, aspect changes, Auto, FSR 1, Revert and relaunch. Both fixed choices survived separate launches. These events exercise the app’s actual controls. They do not test finger placement.
- A forced GPU validation error on the second startup target at 1440p caused one 512 × 416 retry. Failing the live change from 720p to 2× did the same. The app preserved the requested value and used 1024 × 832 on the next launch. The failing descriptor was deliberate. Real memory exhaustion can still cause iPadOS to terminate the app.
- MetalFX Spatial scaled the 1024 × 832 scene to the fitted 2731 × 2048 area of a 2732 × 2048 surface. A forced scaler rejection returned to bilinear display. FSR 1 with a 1080p preset used a 960 × 720 scene and a 1440 × 1080 working image.

## Bridge baseline

Both versions use detailed models, 16:10 expanded vertically, bilinear output at 1366 × 1024, normal game speed and the same scripted pad inputs. The baseline has one run per setting in a fresh process. OS and shader caches may persist. The active comparison takes 51.4 seconds of game time inside a wider 71-second transition window.

A PAL tick occurs 50 times per second at full game speed. The renderer interpolates eligible motion. **Sent** counts presentations submitted to Metal. **Shown** counts distinct positive drawable presentation timestamps. p95 and p99 are the 95th and 99th percentiles of the intervals between presentations. Lower intervals mean shorter waits for a new frame.

| 0.0.6 scene | Target fps | Shown fps | Sent fps | p95 / p99 ms | Shown including transition |
| --- | ---: | ---: | ---: | ---: | ---: |
| 960 × 720 | 60 | 59.52 | 59.51 | 29.18 / 29.18 | 59.09 |
| 960 × 720 | 90 | 89.02 | 89.02 | 16.68 / 16.68 | 87.76 |
| 960 × 720 | 120 | 118.61 | 118.61 | 8.34 / 8.34 | 116.08 |
| 1920 × 1440 | 60 | 59.51 | 59.51 | 25.02 / 29.18 | 59.09 |
| 1920 × 1440 | 90 | 89.07 | 89.06 | 16.68 / 16.68 | 87.79 |
| 1920 × 1440 | 120 | 118.57 | 118.57 | 8.34 / 8.34 | 116.03 |

## 60 fps on iPad

In separate development trials the app used the main display clock to adjust future render deadlines. The average stayed close to 60 fps. More frames arrived near the intended 16.67 ms interval. These are one-run comparisons, with no guarantee of the same result on another iPad.

| Scene | Shown fps | p95 / p99 ms | Intervals over 22 ms, 0.0.6 → 0.0.7 | PAL speed |
| --- | ---: | ---: | ---: | ---: |
| 960 × 720 | 59.54 | 20.85 / 20.85 | 7.75% → 0.65% | 99.97% |
| 1920 × 1440 | 59.49 | 20.84 / 20.85 | 6.02% → 0.65% | 99.97% |

## Why some frames take longer

The same 18 of 1,285 source groups on the bridge required original pictures in all six 0.0.6 runs. A separate diagnostic build attributed 16 to camera cuts and two to texture changes that could not be blended safely. Those groups accounted for 96 of the 97 gaps over 30 ms. Preserving the original picture prevents interpolation across a cut.

For ordinary gameplay at 60 fps, a 720p comparison used two runs of the same diagnostic app. A long timer wait often woke late. Leaving the last 4 ms for a second interruptible wait cut average lateness from 2.51 to 0.48 ms. The same deadline applies to both waits. New work can interrupt either one. The share of presentation intervals above 22 ms fell from 5.69% to 2.32%, while intervals over 30 ms rose from 16 to 21. Both runs averaged 59.51 fps at 99.96% game speed.

An experimental minimum display duration reduced the 99th percentile in another 720p pair from 29.18 to 20.85 ms, at the cost of increasing the median delay from submission to display from 13.88 to 16.59 ms. This needed a change inside the Metal backend. The preview uses the standard dependency.

## Movie and dialogue timing

Three 2× runs followed the same route from Kilika’s dock through the Sending and back to 3D. Each run included 5,748 movie audio blocks and 17 matched dialogue events. The table covers about 115 seconds of movie per run. All measurements were silent. The app compared Metal presentation times with the source position consumed by the SDL audio callback. A positive offset means the displayed movie was ahead of the audio reaching that callback. The speaker, wireless output and any change in the timing of spoken words are outside this measurement.

| Audio trial | Median offset | 10th–90th percentile | Median software delay | Movie / mixer speed | Missing frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original 180 ms target | 257 ms | 222–269 ms | 271 ms | 99.998% / 99.960% | 0 |
| Fixed 100 ms target | 177 ms | 142–196 ms | 190 ms | 100.001% / 99.957% | 0 |
| Adaptive target | 125 ms | 125–145 ms | 146 ms | 100.000% / 100.001% | 0 |

The adaptive trial reduced the offset in all 114 complete one-second windows. Its two-second endpoint medians differed by 20 ms, one PAL tick. Endpoint means differed by 1 ms and ten-second medians by less than 0.1 ms. That suggests a steady residual delay. It does not establish lip sync. The fixed 100 ms run also had a 133 ms callback gap after the movie. The subsequent callbacks all received their requested frames.

Adaptive buffering starts with 180 ms of headroom. During stable playback the target falls by 4 ms per second to a minimum of 100 ms. Longer waits between blocks raise the target again. Under **Audio & Language**, turn on **Extra audio buffering** to keep the original target and timing correction if you hear dropouts.

## Pausing and loading

The iPad held buffered sound during both pause menus, a simulated system interruption and simulated output removal. All 214 monitored audio callbacks received the requested frames after those four pauses. Switching to Settings and returning to the app kept all 7,104 queued frames across a 6.08-second pause. The first callback followed Resume by 0.29 ms. The extra buffering control passed 27 programmatic checks across three launches.

Quick Load now pauses output, clears the previous scene’s sound and primes the new queue. One fresh launch and in-process reload of the same bridge checkpoint delivered all 7,717 callback requests. With the same button inputs, the replay after Quick Load exited combat about 7.7 seconds later. Dialogue timing also differed. The pair is excluded from performance comparisons while the cause is under investigation. Keep a separate backup and use save spheres for long-term progress.

## Build and release checks

The [tested source](https://github.com/Borealising/Sinner/commit/cdab5d85e20398d7f3f2de1cf2842829b60237f1) passed the Linux workspace and portable checks with 759 Rust passes, 22 ignored and no failures. The Mac suites reported 502 passes, 19 ignored and no failures, including two additional Metal checks. These totals include repeated targets. Both hosts also passed two portable generation tests. The unsigned preview contained the executable and two metadata files. Source and package scans found no personal files, game images, saves or signing material.

## Still to verify

The sustained 1× and 2× runs, final 60/90/120 fps comparison, visual checks across scenes and upscaler tests under load are still in progress. Physical sleep and wake, real headphone changes, listening tests, other devices and the rest of the story remain open.
