English | [日本語](picture-quality.ja.md)

# Picture quality (the source as 100 %)

How far the video on discs DiscCraft converts falls below the source video. Taking the source as 100 %, the drop is
written as a minus figure (a 3 % drop is −3 %). The nearer to 0 %, the nearer to the source.

- Measured with VMAF (Netflix's score of how alike two videos look to a viewer; ffmpeg's `libvmaf`). Drop = 100 − VMAF.
- Material: two live-action clips made from Xiph's test footage (a running crowd, crowd_run, and a slow town view,
  old_town_cross), 6 seconds each. Both are detailed and hard to compress, so the figures are stricter than for ordinary
  video.
- Measured on 5 December 2026. "Before" is before that day's work (as of M6.645), "now" is as of M12.65 (H.264 measured on 8 December 2026).

As a guide:

| Drop | What it looks like |
|---|---|
| 0 % | Cannot be told from the source |
| −5 % | Almost the same |
| −10 % | A difference shows when you look closely |
| −20 % | Fine detail is clearly soft |
| Below −40 % | Blur or breakup shows at a glance |

## DVD and Blu-ray (MPEG-2)

| How the disc is made | Before | Now | Better by |
|---|---|---|---|
| HD video → DVD (7 Mbps, 2-pass) | −14.0 % | **−4.5 %** | +9.5 |
| HD video → DVD (4 Mbps, 2-pass) | −17.4 % | **−8.7 %** | +8.7 |
| SD video → DVD (7 Mbps, 2-pass) | −5.1 % | **−4.1 %** | +1.0 |
| SD video → DVD (4 Mbps, 2-pass) | −10.2 % | **−8.2 %** | +2.0 |
| 1080i video → DVD (7 Mbps, 2-pass) | −22.0 % | **−11.8 %** | +10.2 |
| 1080i video → DVD (4 Mbps, 2-pass) | −26.8 % | **−17.0 %** | +9.8 |
| SD video → Blu-ray 1080p (MPEG-2, 30 Mbps) | −44.9 % | **−17.1 %** | +27.8 |
| SD 480i → Blu-ray 1080i (MPEG-2, 25 Mbps) | −61.7 % | **−30.3 %** | +31.4 |

- For a DVD made from HD video, the "source" is the HD video cleanly scaled down to the DVD's size (ffmpeg's Lanczos).
  This favours anything that scales down with Lanczos, so for comparisons with other tools see the fair measurement in
  "Against other ways of making the disc" below.
- For a Blu-ray made from SD video, the "source" is the HD video the SD video was made from. The SD video has already
  lost fine detail, so no enlargement reaches 0 %.
- For 1080i → DVD the "source" is the original 50p frames scaled to the DVD's size and woven into two fields. VMAF is
  not made for interlaced video, so it was also measured field by field (7 Mbps −12.7 %, 4 Mbps −17.3 %: about the
  same). By pixel error (PSNR) and structural likeness (SSIM) it got better as well (7 Mbps: 29.83 → 32.64 dB, SSIM
  0.905 → 0.937).

## Blu-ray H.264 (1080p)

| How it is made | DiscCraft before | DiscCraft now | Encore | x264 (for reference) |
|---|---|---|---|---|
| 8 Mbps, 2-pass | −21.4 % | **−7.4 %** | −12.4 % | −7.7 % |
| 8 Mbps, 1-pass | −15.8 % | **−9.5 %** | — | — |
| 25 Mbps, 2-pass | −4.0 % | **−1.4 %** | −2.2 % | −1.6 % |
| 25 Mbps, 1-pass | −3.8 % | **−1.2 %** | — | — |

- Encore is Adobe Encore CS6's output with the same settings (Blu-ray H.264, High Quality / Long Form).
- x264 is ffmpeg's libx264 (2-pass, `-preset medium -tune psnr`, the same High@4.1, GOP, 2 B pictures and 4 slices),
  used only for comparison (DiscCraft does not use it).
- 720p at 59.94 made from 29.97 or 23.976 video used only 6.3 Mbps of a 25 Mbps target, and its picture broke up; it
  now uses 24.8 Mbps.
- The H.264 work runs on DiscCraft's fork of craft-libs (craft-libs pull request #5470).

## Against other ways of making the disc

Next to Encore's own transcoding, Premiere Pro's export made beforehand (the usual workaround in Encore's day), and
ffmpeg (its defaults and its best settings, given time). Same material and bit rates throughout.

| How the disc is made | DiscCraft now | Premiere export beforehand | ffmpeg defaults | ffmpeg best | Encore |
|---|---|---|---|---|---|
| SD video → DVD (4 Mbps, 2-pass) | **−8.2 %** | −12.7 % | −10.4 % | −8.4 % | — |
| SD video → DVD (7 Mbps, 2-pass) | **−4.1 %** | −6.4 % | −5.3 % | **−4.1 %** | — |
| HD video → DVD (4 Mbps, 2-pass) * | **−33.2 %** | −40.3 % | −36.8 % | −33.5 % | — |
| HD video → DVD (7 Mbps, 2-pass) * | **−24.9 %** | −30.4 % | −27.4 % | −25.0 % | — |
| 1080i video → DVD (4 Mbps, 2-pass) | **−17.0 %** | — | −23.6 % | −17.2 % | — |
| 1080i video → DVD (7 Mbps, 2-pass) | −11.8 % | — | −19.2 % | **−11.7 %** | — |
| 1080i video → 720p 59.94 (MPEG-2, 25 Mbps, 2-pass) * | **−19.5 %** | — | −21.6 % | −20.1 % | — |
| 1080i video → 720p 59.94 (H.264, 25 Mbps, 2-pass) * | **−16.3 %** | — | −17.3 % | −16.8 % | — |
| SD video → Blu-ray 1080p (MPEG-2, 30 Mbps) | **−17.1 %** | — | −17.6 % | −17.4 % | — |
| SD 480i → Blu-ray 1080i (MPEG-2, 25 Mbps) | **−30.3 %** | — | −40.3 % | −31.1 % | — |
| HD → Blu-ray H.264 (8 Mbps, 2-pass) | **−7.4 %** | −10.3 % | −8.8 % | −7.6 % | −12.4 % |
| HD → Blu-ray H.264 (25 Mbps, 2-pass) | **−1.4 %** | −2.1 % | −2.5 % | −1.5 % | −2.2 % |

- The rows marked * scale the picture down, so they are measured fairly: every result is scaled back to the source
  size (1920 x 1080) the same way (Lanczos) and compared with the HD source. The reference has nothing to do with
  anyone's way of scaling, so it favours none of them (scaled back with bicubic, the order is the same). Changing the
  size alone loses something, so even an unencoded picture does not reach 0 % (HD → DVD −14.2 %, 1080i → 720p
  −1.4 %). These figures cannot be compared with the unmarked figures in the tables above.
- Premiere is Premiere Pro CS6's Export ▸ Media (the MPEG2-DVD and H.264 Blu-ray presets, VBR 2-pass, Maximum Render
  Quality on). For HD → DVD it scales the picture to 704 wide with 8-pixel black bars at the sides, so the bars are
  cut off before scaling back. Adobe Media Encoder CS6 on its own had no DVD or Blu-ray exporter, so the files were
  exported from Premiere (the encoder inside is the same).
- ffmpeg defaults: only the bit rate and two passes set. ffmpeg best: MPEG-2 with trellis quantisation and the other
  slow options, H.264 with x264's `-preset slow -tune psnr` (ffmpeg's default H.264 is x264's default, `-preset medium`). ffmpeg is used only for
  comparison (DiscCraft does not use it).
- With one pass, DiscCraft gives −20.5 % (MPEG-2) and −17.7 % (H.264, measured before M12.65) in the two 1080i → 720p rows.
- In the three rows that resize interlaced video and keep it interlaced (1080i → DVD, 480i → 1080i), ffmpeg's best
  makes pictures at each field's moment with bwdif, resizes them and interlaces them again (resizing the fields as
  they are, `scale=…:interl=1`, gives 1080i → DVD −22.3 % at 4 Mbps and −18.5 % at 7 Mbps, 480i → 1080i −39.7 %). For
  1080i → DVD at 7 Mbps DiscCraft is ahead by PSNR (32.64 dB against 32.19 dB) and 0.1 behind by VMAF.
- In the two SD → Blu-ray rows DiscCraft makes one pass and ffmpeg two (ffmpeg's one pass: −17.6 % and −41.1 %).
- Encore's DVDs could not be lined up with a reference because of their different picture shape, so they show "—".

## Looking at the pictures

Not only figures: the pictures themselves, side by side. The same place (320 x 180 pixels) of the same frame (frame
101 of 144) is cut out and enlarged twice, pixel for pixel (8 December 2026, as of M9.122).

- How to read them: four pictures for each way of making the disc. Top left is the source; the other three are the
  disc made by DiscCraft, by ffmpeg with its defaults and by ffmpeg at its best. The figure above each is the VMAF
  drop over all 144 frames of that material, in bold for the best of the three (the DVD measured fairly, as the rows
  marked * above).
- Material: the waterfall and the smithy from the test footage the Swedish public broadcaster SVT publishes under
  CC BY 4.0 (SVT Open Content Video Test Suite 2022 – Natural Complexity). The first 144 frames of the 4K 50p
  footage are scaled to 1920 x 1080 and taken as 23.976-frame video. This is other material than in the tables above.
- The settings are the tables' (DVD at 4 Mbps 2-pass, 16:9, film; Blu-ray H.264 at 8 Mbps 2-pass). The DVD is scaled
  up to 1920 x 1080 (Lanczos), as a player shows it, before the cut.

Footage: SVT Open Content Video Test Suite 2022 – Natural Complexity (© Sveriges Television AB,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), ftp://svtopencontent.svt.se/pub/svt_videotestsuite_natural_complexity/).
The pictures here are scaled, encoded, cut out and enlarged, and are under the same CC BY 4.0
(`docs/picture-quality/LICENSE.txt`).

### Waterfall (very hard to compress)

- Falling water and leaves in the wind break up badly in every way of making the disc. The DVD loses −14.7 % from the
  change of size alone.
- On Blu-ray, x264 keeps more of the spray's fine detail and DiscCraft's picture is smoother (SSIM: DiscCraft 0.815,
  x264 defaults 0.846).

#### HD video → DVD (4 Mbps, 2-pass) *

| Source | DiscCraft −48.1 % |
|---|---|
| ![Source](picture-quality/waterfall-source.png) | ![DiscCraft](picture-quality/waterfall-dvd-disccraft.png) |
| ffmpeg defaults −51.8 % | ffmpeg best **−47.6 %** |
| ![ffmpeg defaults](picture-quality/waterfall-dvd-ffmpeg.png) | ![ffmpeg best](picture-quality/waterfall-dvd-ffmpeg-best.png) |

#### HD → Blu-ray H.264 (8 Mbps, 2-pass)

| Source | DiscCraft −28.0 % |
|---|---|
| ![Source](picture-quality/waterfall-source.png) | ![DiscCraft](picture-quality/waterfall-bluray-disccraft.png) |
| ffmpeg defaults −28.6 % | ffmpeg best **−27.0 %** |
| ![ffmpeg defaults](picture-quality/waterfall-bluray-ffmpeg.png) | ![ffmpeg best](picture-quality/waterfall-bluray-ffmpeg-best.png) |

### Smithy (easy to compress)

- At DVD size the sign cannot be read in any of them.
- On Blu-ray, x264's defaults keep a little more of the fine grain of the wood and the letters, and DiscCraft's
  picture is smoother. DiscCraft is ahead by VMAF and PSNR (34.78 dB against 33.90 dB), x264's defaults by SSIM (0.963
  against 0.956).

#### HD video → DVD (4 Mbps, 2-pass) *

| Source | DiscCraft **−34.0 %** |
|---|---|
| ![Source](picture-quality/smithy-source.png) | ![DiscCraft](picture-quality/smithy-dvd-disccraft.png) |
| ffmpeg defaults −40.4 % | ffmpeg best −36.7 % |
| ![ffmpeg defaults](picture-quality/smithy-dvd-ffmpeg.png) | ![ffmpeg best](picture-quality/smithy-dvd-ffmpeg-best.png) |

#### HD → Blu-ray H.264 (8 Mbps, 2-pass)

| Source | DiscCraft **−9.9 %** |
|---|---|
| ![Source](picture-quality/smithy-source.png) | ![DiscCraft](picture-quality/smithy-bluray-disccraft.png) |
| ffmpeg defaults −11.0 % | ffmpeg best −11.2 % |
| ![ffmpeg defaults](picture-quality/smithy-bluray-ffmpeg.png) | ![ffmpeg best](picture-quality/smithy-bluray-ffmpeg-best.png) |

## PAL (25 / 50)

The tables above are NTSC material (29.97 / 23.976). PAL material was made from the same 50p footage and compared the
same way (6 December 2026, as of M6.663).

| How the disc is made | DiscCraft | ffmpeg defaults | ffmpeg best |
|---|---|---|---|
| SD 25p → DVD (4 Mbps, 2-pass) | **−9.9 %** | −12.7 % | −10.2 % |
| SD 25p → DVD (7 Mbps, 2-pass) | **−4.2 %** | −5.7 % | **−4.2 %** |
| HD 1080p25 → DVD (4 Mbps, 2-pass) * | **−34.6 %** | −38.6 % | −35.5 % |
| HD 1080p25 → DVD (7 Mbps, 2-pass) * | **−25.2 %** | −27.5 % | **−25.2 %** |
| 1080i50 → DVD (4 Mbps, 2-pass) | **−16.1 %** | −22.5 % | −17.2 % |
| 1080i50 → DVD (7 Mbps, 2-pass) | **−10.8 %** | −17.4 % | −11.1 % |
| 1080i50 → Blu-ray 1080i (MPEG-2, 25 Mbps, 2-pass) | **−7.9 %** | −13.9 % | −11.6 % |
| 1080i50 → Blu-ray 1080i (H.264, 25 Mbps, 2-pass) | **−5.9 %** | −8.0 % | −6.5 % |
| 1080i50 → 720p50 (MPEG-2, 25 Mbps, 2-pass) * | **−15.6 %** | −18.6 % | −16.9 % |
| 1080i50 → 720p50 (H.264, 25 Mbps, 2-pass) * | **−13.2 %** | −14.2 % | −13.3 % |
| SD 576i50 → Blu-ray 1080i (MPEG-2, 25 Mbps, 2-pass) | **−21.4 %** | −30.8 % | −23.9 % |

- The rows marked * use the same fair measurement as above (scaled back to the source size and compared with the
  source). The interlaced rows were also measured field by field, with the same order.
- Where the figures are equal (SD 25p → DVD 7 Mbps, HD 1080p25 → DVD 7 Mbps), DiscCraft is 0.2–0.5 dB ahead by PSNR.
  In 720p50 H.264 DiscCraft uses 1.7 % more bits (ffmpeg's best, x264, stays under its target).
- PAL SD has 20 % more pixels than NTSC, so at the same bit rate every method scores lower than in NTSC.
- ffmpeg's settings are those of the tables above (on DVD with a 9.8 Mbps maximum and 12-picture GOPs).
- The output was checked too: DVD at 720 x 576, 25 frames a second, 16:9, 25p in the progressive-in-50i form, GOPs of
  at most 15 pictures; Blu-ray 1080i50 and 720p50 decode without errors in ffmpeg's error detection.

## What was changed

| Number | Change |
|---|---|
| M6.646 | MPEG-2 trellis quantisation (coefficient levels chosen by bits and error) |
| M6.647 | MPEG-2 picks how many B pictures by the picture's motion |
| M6.648 | "Use Maximum Render Quality" enlarges with Lanczos |
| M6.649 | "Use Maximum Render Quality" on by default (existing projects too) |
| M6.650 | Slideshow photos scaled down with a filter |
| M6.651 | Interlaced video made into a DVD is filtered field by field |
| M6.652 | Menu backgrounds and picture graphics scaled down with a filter |
| M6.653 | 1080i with its fields kept is filtered field by field, in the picture's planes |
| M12.63 | Blu-ray H.264 (CPU): two-pass, quantisation, I-picture decisions, rate with repeated pictures |
| M6.655 | Interlaced video in a format that does not keep fields (1080p, 720p) deinterlaced by motion seen in the frames around it (1080i → 720p59.94: −34.7 % → −21.9 %) |
| M12.64 | Blu-ray H.264 (CPU): blocks that are predicted from quantised finer (macroblock tree), B-pyramid |
| M6.656 | "Use Maximum Render Quality" scales down with a Lanczos kernel stretched by the scale (HD → DVD 7 Mbps: −9.5 % → −5.0 %) |
| M6.657 | Deinterlacing fills moving areas from 3 lines above and 3 below, and looks for motion in the frames before and after (1080i → 1080p23.976: −20.9 % → −14.9 %; 1080i → 720p59.94, fair measurement: −27.4 % → −22.6 %) |
| M6.658 | DVD transcodes use open GOPs (the GOPs at chapters and layer breaks stay closed) |
| M6.659 | MPEG-2 refines a B picture's two motion vectors together, and counts a vector's bits in the motion search |
| M6.660 | MPEG-2 two-pass lands on its target, B pictures a little finer, trellis λ 0.15 (SD → DVD 4 Mbps: −8.9 % → −8.2 %; HD → DVD 4 Mbps, fair measurement: −34.9 % → −33.2 %) |
| M6.661 | Deinterlacing fills moving areas with a vertical-temporal filter (1080i → 720p59.94, fair measurement, 2-pass: MPEG-2 −21.2 % → −19.5 %, H.264 −18.3 % → −16.6 %) |
| M6.662 | Interlaced video whose height changes is made into pictures at each field's moment, resized and put back into fields (1080i → DVD 7 Mbps: −20.6 % → −12.2 %; 480i → 1080i: −37.7 % → −30.8 %) |
| M6.663 | Interlaced MPEG-2 picks frame or field DCT and prediction by the coded error and bits (1080i → DVD 4 Mbps: −18.0 % → −17.0 %) |
| M12.65 | Blu-ray H.264 (CPU), rounds three to six: transform size and P partitions by rate-distortion cost, one-pass lookahead, two-pass landing, B skip by rate-distortion cost, weighted bi-prediction and joint refinement of its two vectors (8 Mbps 2-pass: −8.9 % → −7.4 %; 25 Mbps 2-pass: −2.1 % → −1.4 %; PSNR 0.1–0.3 dB below x264 slow) |
