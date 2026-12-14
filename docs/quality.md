English | [日本語](quality.ja.md)

# Picture quality (the source as 100 %)

How far the video on discs DiscCraft converts falls below the source video. Taking the source as 100 %, the drop is
written as a minus figure (a 3 % drop is −3 %). The nearer to 0 %, the nearer to the source.

- Measured with VMAF (Netflix's score of how alike two videos look to a viewer; ffmpeg's `libvmaf`). Drop = 100 − VMAF.
- Material: two live-action clips made from Xiph's test footage (a running crowd, crowd_run, and a slow town view,
  old_town_cross), 6 seconds each. Both are detailed and hard to compress, so the figures are stricter than for ordinary
  video.
- Measured on 5 December 2026. "Before" is before that day's work (as of M6.645), "now" is as of M6.739 for MPEG-2 (measured on 9 December 2026) and as of M12.65 for H.264 (measured on 8 December 2026). The one-pass figures are as of M6.741 (MPEG-2, measured on 10 December 2026) and M6.751 (H.264, measured on 11 December 2026).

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
| HD video → DVD (7 Mbps, 2-pass) | −14.0 % | **−4.0 %** | +10.0 |
| HD video → DVD (4 Mbps, 2-pass) | −17.4 % | **−8.0 %** | +9.4 |
| SD video → DVD (7 Mbps, 2-pass) | −5.1 % | **−3.5 %** | +1.6 |
| SD video → DVD (4 Mbps, 2-pass) | −10.2 % | **−7.5 %** | +2.7 |
| 1080i video → DVD (7 Mbps, 2-pass) | −22.0 % | **−11.2 %** | +10.8 |
| 1080i video → DVD (4 Mbps, 2-pass) | −26.8 % | **−16.2 %** | +10.6 |
| SD video → Blu-ray 1080p (MPEG-2, 30 Mbps) | −44.9 % | **−17.0 %** | +27.9 |
| SD 480i → Blu-ray 1080i (MPEG-2, 25 Mbps) | −61.7 % | **−29.6 %** | +32.1 |

- For a DVD made from HD video, the "source" is the HD video cleanly scaled down to the DVD's size (ffmpeg's Lanczos).
  This favors anything that scales down with Lanczos, so for comparisons with other tools see the fair measurement in
  "Against other ways of making the disc" below.
- Since M6.767 a progressive picture made less than half its size is scaled down a little sharper. On seven natural
  clips (six SVT clips and one joining them) made DVDs from 1080p by one pass and measured fairly (scaled back up and
  compared with the 1080p source), the drop is 0.41 points smaller on average at 4 Mbps and 0.76 at 7 Mbps (at most
  1.08 and 1.59; one clip 0.05 larger at 4 Mbps). Measured as this table is, against the source scaled down by
  ffmpeg's Lanczos, the same DVDs come 0.38 and 0.24 points further from it, as that reference is that filter's own
  picture; the table's figures are from before M6.767. Interlaced video made a DVD with its fields kept (1080i) is
  scaled as before: measured field by field against the 1080i source's fields it lost 1.4 and 1.8 points, while the
  same footage made a progressive DVD gained 0.29 and 0.52.
- For a Blu-ray made from SD video, the "source" is the HD video the SD video was made from. The SD video has already
  lost fine detail, so no enlargement reaches 0 %.
- For 1080i → DVD the "source" is the original 50p frames scaled to the DVD's size and woven into two fields. VMAF is
  not made for interlaced video, so it was also measured field by field (7 Mbps −12.4 %, 4 Mbps −16.9 %: about the
  same). By pixel error (PSNR) and structural likeness (SSIM) it got better as well (7 Mbps: 29.83 → 32.38 dB, SSIM
  0.905 → 0.937).
- One pass (the default rate mode) shares its bits as two-pass does since M6.740. Over 20 measured cases (NTSC and
  PAL, SD, HD and interlaced, and two SVT clips) the drop is 0.87 points smaller on average (at most 2.08: PAL HD → DVD
  4 Mbps, fair measurement, −37.5 % → −35.4 %), half the gap to two-pass (1.72 → 0.85 points), and the video lands at
  99.4–99.9 % of its target size (94.1–101.6 % before). Since M6.741 one pass first looks quickly over the whole clip,
  so it knows how hard the pictures still to come are: in the same 20 cases the drop is 0.78 points smaller again (at
  most 1.65: PAL HD → DVD 7 Mbps, fair measurement, −26.0 % → −24.4 %; two cases 0.06 and 0.03 points larger), and
  one pass is now within 0.07 points of two-pass on average. Since M6.744 one pass foretells the pictures still to come as
  the I, P and B pictures it will make them (a scene in motion is mostly P pictures), so it no longer spends too much in
  a moving scene's first seconds: in the same 20 cases the drop is 0.14 points smaller again (none larger; at most 0.39),
  and one pass is now 0.08 points better than two-pass on average. The two-pass rows above are unchanged.

## Blu-ray H.264 (1080p)

| How it is made | DiscCraft before | DiscCraft now | Encore | x264 (for reference) |
|---|---|---|---|---|
| 8 Mbps, 2-pass | −21.4 % | **−7.4 %** | −12.4 % | −7.7 % |
| 8 Mbps, 1-pass | −15.8 % | **−8.7 %** | — | — |
| 25 Mbps, 2-pass | −4.0 % | **−1.4 %** | −2.2 % | −1.6 % |
| 25 Mbps, 1-pass | −3.8 % | **−1.1 %** | — | — |

- Encore is Adobe Encore CS6's output with the same settings (Blu-ray H.264, High Quality / Long Form).
- x264 is ffmpeg's libx264 (2-pass, `-preset medium -tune psnr`, the same High@4.1, GOP, 2 B pictures and 4 slices),
  used only for comparison (DiscCraft does not use it).
- 720p at 59.94 made from 29.97 or 23.976 video used only 6.3 Mbps of a 25 Mbps target, and its picture broke up; it
  now uses 24.8 Mbps.
- The H.264 work runs on DiscCraft's fork of craft-libs (craft-libs pull request #5470).
- M12.68 helps one pass most on calm, detailed footage (SVT's smithy at 8 Mbps: −10.3 % → −9.4 %; two-pass −10.0 % →
  −9.4 %); the busy clips of this table change by 0.1 or less.
- Since M6.751 H.264 one pass also looks quickly over the whole clip first, so it knows how hard the pictures still to
  come are (MPEG-2 has since M6.741). At 8 Mbps one pass, this table's clip goes from −9.4 % to −8.7 %, and 12-second
  clips joining a slow town view and a running crowd from −10.3 % to −9.4 % (in that order) and from −10.6 % to −9.5 %
  (the other way round; two-pass −8.6 % and −8.4 %). At 25 Mbps all three stay within 0.1. The size stays on target;
  encoding takes about 15 % longer.
- Since M6.768 the one-pass plan may spend more than the maximum rate on a busy scene for as long as the buffer lasts
  (before, it held every second to 0.9 of the maximum rate). At 8 Mbps one pass, the SVT clip joining six scenes goes
  from −16.6 % to −16.2 %; the six clips it joins change by 0.05 or less, and 720p at 4 Mbps not at all.

## Against other ways of making the disc

Next to Encore's own transcoding, Premiere Pro's export made beforehand (the usual workaround in Encore's day), and
ffmpeg (its defaults and its best settings, given time). Same material and bit rates throughout.

| How the disc is made | DiscCraft now | Premiere export beforehand | ffmpeg defaults | ffmpeg best | Encore |
|---|---|---|---|---|---|
| SD video → DVD (4 Mbps, 2-pass) | **−7.5 %** | −12.7 % | −10.4 % | −8.4 % | — |
| SD video → DVD (7 Mbps, 2-pass) | **−3.5 %** | −6.4 % | −5.3 % | −4.1 % | — |
| HD video → DVD (4 Mbps, 2-pass) * | **−32.1 %** | −40.3 % | −36.8 % | −33.5 % | — |
| HD video → DVD (7 Mbps, 2-pass) * | **−23.9 %** | −30.4 % | −27.4 % | −25.0 % | — |
| 1080i video → DVD (4 Mbps, 2-pass) | **−16.2 %** | — | −23.6 % | −17.2 % | — |
| 1080i video → DVD (7 Mbps, 2-pass) | **−11.2 %** | — | −19.2 % | −11.7 % | — |
| 1080i video → 720p 59.94 (MPEG-2, 25 Mbps, 2-pass) * | **−19.0 %** | — | −21.6 % | −20.1 % | — |
| 1080i video → 720p 59.94 (H.264, 25 Mbps, 2-pass) * | **−16.3 %** | — | −17.3 % | −16.8 % | — |
| SD video → Blu-ray 1080p (MPEG-2, 30 Mbps) | **−17.0 %** | — | −17.6 % | −17.4 % | — |
| SD 480i → Blu-ray 1080i (MPEG-2, 25 Mbps) | **−29.6 %** | — | −40.3 % | −31.1 % | — |
| HD → Blu-ray H.264 (8 Mbps, 2-pass) | **−7.4 %** | −10.3 % | −8.8 % | −7.6 % | −12.4 % |
| HD → Blu-ray H.264 (25 Mbps, 2-pass) | **−1.4 %** | −2.1 % | −2.5 % | −1.5 % | −2.2 % |

- The rows marked * scale the picture down, so they are measured fairly: every result is scaled back to the source
  size (1920 x 1080) the same way (Lanczos) and compared with the HD source. The reference has nothing to do with
  anyone's way of scaling, so it favors none of them (scaled back with bicubic, the order is the same). Changing the
  size alone loses something, so even an unencoded picture does not reach 0 % (HD → DVD −14.2 %, 1080i → 720p
  −1.4 %). These figures cannot be compared with the unmarked figures in the tables above.
- Premiere is Premiere Pro CS6's Export ▸ Media (the MPEG2-DVD and H.264 Blu-ray presets, VBR 2-pass, Maximum Render
  Quality on). For HD → DVD it scales the picture to 704 wide with 8-pixel black bars at the sides, so the bars are
  cut off before scaling back. Adobe Media Encoder CS6 on its own had no DVD or Blu-ray exporter, so the files were
  exported from Premiere (the encoder inside is the same).
- ffmpeg defaults: only the bit rate and two passes set. ffmpeg best: MPEG-2 with trellis quantization and the other
  slow options, H.264 with x264's `-preset slow -tune psnr` (ffmpeg's default H.264 is x264's default, `-preset medium`). ffmpeg is used only for
  comparison (DiscCraft does not use it).
- With one pass, DiscCraft gives −19.0 % (MPEG-2, as of M6.741) and −17.2 % (H.264, as of M6.751; −17.1 % before it) in the two 1080i → 720p rows.
- In the three rows that resize interlaced video and keep it interlaced (1080i → DVD, 480i → 1080i), ffmpeg's best
  makes pictures at each field's moment with bwdif, resizes them and interlaces them again (resizing the fields as
  they are, `scale=…:interl=1`, gives 1080i → DVD −22.3 % at 4 Mbps and −18.5 % at 7 Mbps, 480i → 1080i −39.7 %). For
  1080i → DVD at 7 Mbps DiscCraft is ahead by PSNR as well (32.38 dB against 32.19 dB).
- In the two SD → Blu-ray rows DiscCraft makes one pass and ffmpeg two (ffmpeg's one pass: −17.6 % and −41.1 %).
- Encore's DVDs could not be lined up with a reference because of their different picture shape, so they show "—".

## Looking at the pictures

Not only figures: the pictures themselves, side by side. The same place (320 x 180 pixels) of the same frame (frame
101 of 144) is cut out and enlarged twice, pixel for pixel (9 December 2026, as of M6.739).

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
(`docs/quality/LICENSE.txt`).

### Waterfall (very hard to compress)

- Falling water and leaves in the wind break up badly in every way of making the disc. The DVD loses −14.7 % from the
  change of size alone.
- On Blu-ray, x264 keeps more of the spray's fine detail and DiscCraft's picture is smoother (SSIM: DiscCraft 0.815,
  x264 defaults 0.846).

#### HD video → DVD (4 Mbps, 2-pass) *

| Source | DiscCraft **−46.5 %** |
|---|---|
| ![Source](quality/waterfall-source.png) | ![DiscCraft](quality/waterfall-dvd-disccraft.png) |
| ffmpeg defaults −51.8 % | ffmpeg best −47.6 % |
| ![ffmpeg defaults](quality/waterfall-dvd-ffmpeg.png) | ![ffmpeg best](quality/waterfall-dvd-ffmpeg-best.png) |

#### HD → Blu-ray H.264 (8 Mbps, 2-pass)

| Source | DiscCraft −28.0 % |
|---|---|
| ![Source](quality/waterfall-source.png) | ![DiscCraft](quality/waterfall-bluray-disccraft.png) |
| ffmpeg defaults −28.6 % | ffmpeg best **−27.0 %** |
| ![ffmpeg defaults](quality/waterfall-bluray-ffmpeg.png) | ![ffmpeg best](quality/waterfall-bluray-ffmpeg-best.png) |

### Smithy (easy to compress)

- At DVD size the sign cannot be read in any of them.
- On Blu-ray, x264's defaults keep a little more of the fine grain of the wood and the letters, and DiscCraft's
  picture is smoother. DiscCraft is ahead by VMAF and PSNR (34.78 dB against 33.90 dB), x264's defaults by SSIM (0.963
  against 0.956).

#### HD video → DVD (4 Mbps, 2-pass) *

| Source | DiscCraft **−33.5 %** |
|---|---|
| ![Source](quality/smithy-source.png) | ![DiscCraft](quality/smithy-dvd-disccraft.png) |
| ffmpeg defaults −40.4 % | ffmpeg best −36.7 % |
| ![ffmpeg defaults](quality/smithy-dvd-ffmpeg.png) | ![ffmpeg best](quality/smithy-dvd-ffmpeg-best.png) |

#### HD → Blu-ray H.264 (8 Mbps, 2-pass)

| Source | DiscCraft **−9.9 %** |
|---|---|
| ![Source](quality/smithy-source.png) | ![DiscCraft](quality/smithy-bluray-disccraft.png) |
| ffmpeg defaults −11.0 % | ffmpeg best −11.2 % |
| ![ffmpeg defaults](quality/smithy-bluray-ffmpeg.png) | ![ffmpeg best](quality/smithy-bluray-ffmpeg-best.png) |

## PAL (25 / 50)

The tables above are NTSC material (29.97 / 23.976). PAL material was made from the same 50p footage and compared the
same way (9 December 2026, as of M6.739; the H.264 rows 6 December 2026, as of M6.663).

| How the disc is made | DiscCraft | ffmpeg defaults | ffmpeg best |
|---|---|---|---|
| SD 25p → DVD (4 Mbps, 2-pass) | **−9.1 %** | −12.7 % | −10.2 % |
| SD 25p → DVD (7 Mbps, 2-pass) | **−3.5 %** | −5.7 % | −4.2 % |
| HD 1080p25 → DVD (4 Mbps, 2-pass) * | **−33.7 %** | −38.6 % | −35.5 % |
| HD 1080p25 → DVD (7 Mbps, 2-pass) * | **−24.1 %** | −27.5 % | −25.2 % |
| 1080i50 → DVD (4 Mbps, 2-pass) | **−15.4 %** | −22.5 % | −17.2 % |
| 1080i50 → DVD (7 Mbps, 2-pass) | **−10.1 %** | −17.4 % | −11.1 % |
| 1080i50 → Blu-ray 1080i (MPEG-2, 25 Mbps, 2-pass) | **−7.4 %** | −13.9 % | −11.6 % |
| 1080i50 → Blu-ray 1080i (H.264, 25 Mbps, 2-pass) | **−5.9 %** | −8.0 % | −6.5 % |
| 1080i50 → 720p50 (MPEG-2, 25 Mbps, 2-pass) * | **−15.2 %** | −18.6 % | −16.9 % |
| 1080i50 → 720p50 (H.264, 25 Mbps, 2-pass) * | **−13.2 %** | −14.2 % | −13.3 % |
| SD 576i50 → Blu-ray 1080i (MPEG-2, 25 Mbps, 2-pass) | **−21.2 %** | −30.8 % | −23.9 % |

- The rows marked * use the same fair measurement as above (scaled back to the source size and compared with the
  source). The interlaced rows were also measured field by field, with the same order.
- In the two rows where the figures were equal before M6.739 (SD 25p → DVD 7 Mbps, HD 1080p25 → DVD 7 Mbps),
  DiscCraft is now ahead by VMAF. By PSNR it is 0.1 dB behind ffmpeg's best in the first (34.60 dB against 34.71 dB)
  and 0.4 dB ahead in the second (28.59 dB against 28.15 dB). In 720p50 H.264 DiscCraft uses 1.7 % more bits
  (ffmpeg's best, x264, stays under its target).
- PAL SD has 20 % more pixels than NTSC, so at the same bit rate every method scores lower than in NTSC.
- ffmpeg's settings are those of the tables above (on DVD with a 9.8 Mbps maximum and 12-picture GOPs).
- The output was checked too: DVD at 720 x 576, 25 frames a second, 16:9, 25p in the progressive-in-50i form, GOPs of
  at most 15 pictures; Blu-ray 1080i50 and 720p50 decode without errors in ffmpeg's error detection.

## What was changed

| Number | Change |
|---|---|
| M6.646 | MPEG-2 trellis quantization (coefficient levels chosen by bits and error) |
| M6.647 | MPEG-2 picks how many B pictures by the picture's motion |
| M6.648 | "Use Maximum Render Quality" enlarges with Lanczos |
| M6.649 | "Use Maximum Render Quality" on by default (existing projects too) |
| M6.650 | Slideshow photos scaled down with a filter |
| M6.651 | Interlaced video made into a DVD is filtered field by field |
| M6.652 | Menu backgrounds and picture graphics scaled down with a filter |
| M6.653 | 1080i with its fields kept is filtered field by field, in the picture's planes |
| M12.63 | Blu-ray H.264 (CPU): two-pass, quantization, I-picture decisions, rate with repeated pictures |
| M6.655 | Interlaced video in a format that does not keep fields (1080p, 720p) deinterlaced by motion seen in the frames around it (1080i → 720p59.94: −34.7 % → −21.9 %) |
| M12.64 | Blu-ray H.264 (CPU): blocks that are predicted from quantized finer (macroblock tree), B-pyramid |
| M6.656 | "Use Maximum Render Quality" scales down with a Lanczos kernel stretched by the scale (HD → DVD 7 Mbps: −9.5 % → −5.0 %) |
| M6.657 | Deinterlacing fills moving areas from 3 lines above and 3 below, and looks for motion in the frames before and after (1080i → 1080p23.976: −20.9 % → −14.9 %; 1080i → 720p59.94, fair measurement: −27.4 % → −22.6 %) |
| M6.658 | DVD transcodes use open GOPs (the GOPs at chapters and layer breaks stay closed) |
| M6.659 | MPEG-2 refines a B picture's two motion vectors together, and counts a vector's bits in the motion search |
| M6.660 | MPEG-2 two-pass lands on its target, B pictures a little finer, trellis λ 0.15 (SD → DVD 4 Mbps: −8.9 % → −8.2 %; HD → DVD 4 Mbps, fair measurement: −34.9 % → −33.2 %) |
| M6.661 | Deinterlacing fills moving areas with a vertical-temporal filter (1080i → 720p59.94, fair measurement, 2-pass: MPEG-2 −21.2 % → −19.5 %, H.264 −18.3 % → −16.6 %) |
| M6.662 | Interlaced video whose height changes is made into pictures at each field's moment, resized and put back into fields (1080i → DVD 7 Mbps: −20.6 % → −12.2 %; 480i → 1080i: −37.7 % → −30.8 %) |
| M6.663 | Interlaced MPEG-2 picks frame or field DCT and prediction by the coded error and bits (1080i → DVD 4 Mbps: −18.0 % → −17.0 %) |
| M12.65 | Blu-ray H.264 (CPU), rounds three to six: transform size and P partitions by rate-distortion cost, one-pass lookahead, two-pass landing, B skip by rate-distortion cost, weighted bi-prediction and joint refinement of its two vectors (8 Mbps 2-pass: −8.9 % → −7.4 %; 25 Mbps 2-pass: −2.1 % → −1.4 %; PSNR 0.1–0.3 dB below x264 slow) |
| M6.739 | MPEG-2 quantizes the difference from the predicted picture more coarsely the finer the detail (SD → DVD 4 Mbps: −8.2 % → −7.5 %; HD → DVD 4 Mbps, fair measurement: −33.2 % → −32.1 %) |
| M6.740 | MPEG-2 one pass shares its bits as two-pass does (20 cases: 0.87 points better on average, at most 2.08; the size within 1 % of the target) |
| M12.68 | Blu-ray H.264 (CPU) one pass: an I picture quantized by what it costs the P pictures after it, still detail quantized finer (smithy 8 Mbps one pass: −10.3 % → −9.4 %) |
| M6.741 | MPEG-2 one pass looks over the whole clip first and shares its bits by what is still to come (20 cases: 0.78 points better on average, at most 1.65; within 0.07 of two-pass on average) |
| M6.744 | MPEG-2 one pass foretells the pictures still to come as the I, P and B pictures it will make them (20 cases: 0.14 points better on average, at most 0.39, none worse; 0.08 better than two-pass on average) |
| M6.751 | Blu-ray H.264 (CPU) one pass looks over the whole clip first and shares its bits by what is still to come (8 Mbps one pass: −9.4 % → −8.7 %; about 1 point better on clips joining two scenes; 25 Mbps within 0.1) |
| M6.767 | A progressive picture made less than half its size (HD → DVD) is scaled down a little sharper (seven clips, one pass, fair measurement: 0.41 points better on average at 4 Mbps and 0.76 at 7 Mbps) |
| M6.768 | Blu-ray H.264 (CPU) one pass spends more than the maximum rate on a busy scene while the buffer lasts (8 Mbps, SVT clip joining six scenes: −16.6 % → −16.2 %; the other clips within 0.05) |

# Sound quality (AC-3 and LPCM, the source as 100 %)

How the sound DiscCraft makes from audio that does not fit a disc (FLAC, AAC, MP3, Ogg and so on) compares with the
source: AC-3 (Dolby Digital) as usual, and LPCM when PCM is chosen on a DVD. As with the picture quality above, the
source is 100 % and the loss is written as a minus figure. The nearer 0 %, the nearer the source. Sound that goes
onto a disc as it is (48 kHz WAV, AC-3 and so on) is not converted, so it loses nothing.

- Measure: a score of how much the sound is heard as the source (Google's ViSQOL v3, audio mode). The score is a
  MOS-LQO (1 to 5, higher is better); the source against itself scores 4.73. With 4.73 as 100 % and 1 as 0 %, the
  loss = (4.73 − score) ÷ (4.73 − 1) × 100.
- Conversion: DiscCraft's usual settings (192 kbit/s for stereo, 48 kHz). The source's sound is given as FLAC, a DVD
  is built, and the AC-3 is taken from its VOB.
- Compared with: ffmpeg's AC-3 encoder (`ac3`) at 192 kbit/s (the same as DiscCraft) and 448 kbit/s (the most a DVD's
  AC-3 can have).
- Every AC-3 is decoded by the same decoder (ffmpeg) and lined up in time before the comparison.
- Sources: the six below (11 seconds each, 48 kHz, 16-bit, stereo).
- Measured on 9 December 2026. "Before" is before the work on the AC-3 encoder (the version of 8 December 2026), "now"
  is after it.

A guide (the score's 1 to 5 are the same five steps as the scores people give when they listen):

| Score (MOS-LQO) | Loss | Heard as |
|---|---|---|
| 4.73 | 0 % | the same as the source |
| 4 | −20 % | good |
| 3 | −46 % | fair |
| 2 | −73 % | poor |

## Sound formats on the discs and what DiscCraft does with each

| Disc | Sound format | Makes it (converts to it) | Puts it in as it is | Cannot |
|---|---|---|---|---|
| DVD | LPCM | sound set to PCM in its transcode settings (48 kHz, 16-bit, stereo or 5.1); WAV clips that are moved, trimmed or joined; menu sound | WAV at 48 or 96 kHz, 16, 20 or 24-bit | — |
| DVD | Dolby Digital (AC-3) | the usual form of converted sound (192 kbit/s for stereo, 448 kbit/s for 5.1) | AC-3 files, and the AC-3 of MPEG program and transport streams | — |
| DVD | MPEG-1 Layer II (PAL DVD only) | — | on a PAL DVD, `.mp2` and `.mpa` at 48 kHz | cannot make it (on an NTSC DVD it is converted to Dolby Digital) |
| DVD | DTS | — | `.dts` and the DTS in videos (48 kHz, up to 1509.75 kbit/s; of DTS-HD, its core) | cannot make it |
| Blu-ray | LPCM | WAV clips that are moved, trimmed or joined; menu sound (48 kHz, 16-bit) | WAV at 48, 96 or 192 kHz, 16, 20 or 24-bit (up to 8 channels and 27.648 Mbit/s) | other converted sound cannot be made PCM (it becomes Dolby Digital) |
| Blu-ray | Dolby Digital (AC-3) | the usual form of converted sound (as on a DVD) | as on a DVD; also the Dolby Digital carried in the Dolby TrueHD of an imported Blu-ray | — |
| Blu-ray | DTS | — | as on a DVD; also the core of the DTS and DTS-HD of an imported Blu-ray | cannot make it |
| Blu-ray | Dolby TrueHD | — | — | cannot make it or put it in as it is (from an imported Blu-ray, and from an `.m2ts` or `.ts`, the Dolby Digital in it goes in) |
| Blu-ray | DTS-HD Master Audio | — | — | cannot make it or put it in as it is (its DTS core goes in) |
| Blu-ray | Dolby Digital Plus (E-AC-3) | — | — | cannot make it or put it in as it is (it is converted to Dolby Digital) |

What goes in as it is does not change, so only the sound DiscCraft converts is compared here.

## AC-3 (stereo, 192 kbit/s)

| Source | Before | Now | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| Orchestra | −33.6 % | **−1.6 %** | −2.0 % | −0.9 % |
| String quartet | −51.3 % | **−0.2 %** | −0.2 % | 0 % |
| Harpsichord | −5.6 % | **−0.7 %** | −4.1 % | −1.0 % |
| Guitar | −19.2 % | **−0.4 %** | −1.7 % | 0 % |
| Music with drums | −41.2 % | **−0.2 %** | −0.2 % | 0 % |
| Speech | −25.8 % | **−0.7 %** | −2.8 % | −2.5 % |
| **Mean** | −29.4 % | **−0.6 %** | −1.8 % | −0.7 % |

Scores (MOS-LQO):

| Source | Before | Now | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| Orchestra | 3.48 | **4.67** | 4.66 | 4.70 |
| String quartet | 2.82 | **4.72** | 4.72 | 4.73 |
| Harpsichord | 4.52 | **4.71** | 4.58 | 4.70 |
| Guitar | 4.01 | **4.72** | 4.67 | 4.73 |
| Music with drums | 3.20 | **4.72** | 4.73 | 4.73 |
| Speech | 3.77 | **4.71** | 4.63 | 4.64 |
| **Mean** | 3.63 | **4.71** | 4.66 | 4.71 |

## Sound not at 48 kHz (a CD's 44.1 kHz and so on)

A disc's sound is 48 kHz, so sound at a CD's 44.1 kHz or DV's 32 kHz is made 48 kHz before it is made AC-3. The six
sources above were made 44.1 kHz 16-bit (by ffmpeg's soxr at its highest precision) and given to DiscCraft, and the
48 kHz sound DiscCraft made of them (before AC-3) was compared with the 48 kHz original. The yardstick is the same
44.1 kHz sound made 48 kHz by ffmpeg's soxr at its highest precision.

| Source | Before | Now | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | −4.3 % | **−0.3 %** | −0.3 % |
| String quartet | −5.4 % | **0 %** | 0 % |
| Harpsichord | −1.6 % | **−0.3 %** | −0.3 % |
| Guitar | −6.0 % | **0 %** | 0 % |
| Music with drums | −15.8 % | **0 %** | 0 % |
| Speech | −7.9 % | **−1.4 %** | −1.6 % |
| **Mean** | −6.8 % | **−0.3 %** | −0.4 % |

"Before" is linear interpolation between two samples (DiscCraft's old conversion) worked out at the same positions (for
the orchestra it gives the same SNR as the old version's real output). Linear interpolation lost treble (for 44.1 kHz
sound, 1.4 dB off 8 to 12 kHz and 4.9 dB off 18 to 20 kHz) and added folded-back sound. Now it is band-limited
interpolation (a Kaiser-windowed sinc), flat to 20 kHz.

## LPCM (when PCM is chosen)

On a DVD, sound that is converted goes on as 48 kHz 16-bit LPCM instead of Dolby Digital when its **Transcode Settings**
say **PCM** (1.536 Mbit/s for stereo). The sources' sound was given as FLAC, a DVD was built with every sound set to
PCM, and the LPCM taken from its VOB (by ffmpeg) was compared with the source. The yardsticks are the same FLAC made
48 kHz 16-bit by ffmpeg (swr with its usual settings, and soxr at its highest precision). Every sound is given to
ViSQOL at 48 kHz.

### 44.1 kHz 16-bit sound

As in the section above, the six sources were made 44.1 kHz 16-bit (by ffmpeg's soxr at its highest precision) and
given to DiscCraft, and the result was compared with the 48 kHz original.

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **−0.3 %** | −0.4 % | −0.3 % |
| String quartet | **0 %** | 0 % | 0 % |
| Harpsichord | **−0.3 %** | −0.4 % | −0.3 % |
| Guitar | **0 %** | 0 % | 0 % |
| Music with drums | **0 %** | 0 % | 0 % |
| Speech | **−1.4 %** | −1.8 % | −1.6 % |
| **Mean** | **−0.3 %** | −0.4 % | −0.4 % |

Scores (MOS-LQO):

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **4.72** | 4.72 | 4.72 |
| String quartet | **4.73** | 4.73 | 4.73 |
| Harpsichord | **4.72** | 4.72 | 4.72 |
| Guitar | **4.73** | 4.73 | 4.73 |
| Music with drums | **4.73** | 4.73 | 4.73 |
| Speech | **4.68** | 4.67 | 4.67 |
| **Mean** | **4.72** | 4.72 | 4.72 |

### 48 kHz 24-bit sound

The 24-bit sound was given as FLAC (a 24-bit WAV is not converted: it goes on as 24-bit LPCM as it is). The orchestra,
the string quartet and the music with drums were recorded at 48 kHz 24-bit, and the same parts as the sources above
were cut from the recordings. The harpsichord (recorded at 96 kHz 16-bit) and the guitar (44.1 kHz 16-bit) were made
48 kHz 24-bit from their recordings by ffmpeg's soxr at its highest precision. The speech was recorded at 16 bits, so
its 24 bits have the low 8 bits zero. Each was compared with the 24-bit sound itself. In brackets: how small the error
of making it 16-bit is (SNR; the higher, the nearer the source).

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **0 %** (86.0 dB) | 0 % (80.0 dB) | 0 % (80.0 dB) |
| String quartet | **0 %** (71.9 dB) | 0 % (66.0 dB) | 0 % (66.0 dB) |
| Harpsichord | **0 %** (82.0 dB) | 0 % (76.0 dB) | 0 % (76.0 dB) |
| Guitar | **0 %** (81.2 dB) | 0 % (75.2 dB) | 0 % (75.2 dB) |
| Music with drums | **0 %** (79.1 dB) | 0 % (73.1 dB) | 0 % (73.1 dB) |
| Speech | **0 %** (the same as the source) | 0 % (the same as the source) | 0 % (the same as the source) |
| **Mean** | **0 %** | 0 % | 0 % |

The scores (MOS-LQO) are all 4.73.

- 48 kHz 16-bit sound (FLAC and so on) made LPCM does not differ from the source in a single sample (every sample of
  the six sources was compared).
- The LPCM of 44.1 kHz sound is the same, sample for sample, as the 48 kHz sound DiscCraft made of it in the section
  above.
- 24-bit sound is rounded to the nearest 16-bit value, without dither (every sample was the rounded value). ffmpeg's
  usual settings drop the low 8 bits (every sample was the truncated value), so its error is 6 dB larger. soxr does
  nothing at 48 kHz to 48 kHz: its output was the same as the usual settings'.
- ViSQOL could not tell any of the 16-bit errors apart from the source (ffmpeg with triangular dither added also
  scored 0 %).

## Sources

| Source | What it is | Origin and license |
|---|---|---|
| Orchestra | Grieg, "In the Hall of the Mountain King" from Peer Gynt Suite No. 1 (the full orchestra with cymbals) | played by the Musopen Symphony, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Grieg_-_Peer_Gynt_Suite_No._1,_Op._46_-_IV._In_the_Hall_of_the_Mountain_King_%28Musopen_Symphony%29.flac)) |
| String quartet | Haydn, String Quartet "The Lark", first movement (quiet; most of it is soft) | played by the Musopen String Quartet, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Haydn_-_String_Quartet,_Op._64_No._5_in_D_major_%27The_Lark%27_-_I._Allegro_moderato_%28Musopen_String_Quartet%29.flac)) |
| Harpsichord | Daquin, "Le Coucou" | played by Richard D Siegel, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Louis-Claude_Daquin_Le_Coucou.flac)) |
| Guitar | Albéniz, "Asturias (Leyenda)" | played by Michael Laucke, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Legend_%28Leyenda%29_performed_by_Michael_Laucke.flac)) |
| Music with drums | "Speakeasy" | by Peeeeet, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Speakeasy.flac)) |
| Speech | English read by a man and a woman (recorded without noise) | the clean test set of C. Valentini-Botinhao, Noisy speech database for training speech enhancement algorithms and TTS models (University of Edinburgh, 2017), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) ([DOI 10.7488/ds/2117](https://doi.org/10.7488/ds/2117)) |

Only the scores are given here; the sound itself is not handed out.

## What changed

- The AC-3 encoder (craft-libs' craft-audio; DiscCraft uses a version with this work in it):
  - Short transforms (short blocks) only where a sound starts. Everywhere else the long transform codes down to the
    bass in finer steps
  - Where the left and right of stereo are alike, they are coded as their sum and difference (rematrixing)
  - A frequency band left with no bits comes back as noise of about the right level, not silence (dither)
  - At higher bit rates the coded band is wider (from 19.8 kHz to 21.75 kHz at 192 kbit/s stereo, up to AC-3's top,
    23.7 kHz, at 448 kbit/s)
  - Short blocks code the whole band too
  - Mono at 96 kbit/s and stereo at 448 kbit/s improved the same way. AC-3 encoding takes 10 to 20 % longer (0.5 s
    becomes 0.6 s for 11 seconds of sound)
- Sound not at 48 kHz: band-limited interpolation instead of linear interpolation between two samples (the section
  above)
