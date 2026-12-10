# Blu-ray format qualification

Use this checklist when proposing a change that preserves additional audio or video formats on Blu-ray. Compare the source,
the authored disc and playback separately. Record the DiscCraft revision, tool versions, selected playlist, stream PIDs and
any range or trim used in the test.

## Format references

References checked on 11 December 2026.

| Area | Reference |
| --- | --- |
| HD Blu-ray and Ultra HD Blu-ray | The Blu-ray Disc License Office lists Part 3 v2.5 for 2D BD-ROM under ROM2 and Part 3 v3.2 for Ultra HD under ROM4. ROM4 also lists the UDF 2.50 disc file system. Use the applicable Part 3 for BDMV application structures and disc-specific transport constraints. [ROM2](https://blu-raydisc.info/format-spec/rom2-spec.php), [ROM4](https://blu-raydisc.info/format-spec/rom4-spec.php), [access to the specification books](https://blu-raydisc.info/format-spec/study-eval-how-to.php). |
| Video and transport | AVC and HEVC define the elementary streams. H.222.0 defines MPEG-2 Systems, including TS and PES. [ITU-T H.264 V16](https://www.itu.int/ITU-T/recommendations/rec.aspx?rec=H.264), [ITU-T H.265 V11](https://www.itu.int/rec/T-REC-H.265-202601-I/en), [ITU-T H.222.0](https://www.itu.int/rec/T-REC-H.222.0-202504-I/en). |
| HDR10 and HDR10+ | Check PQ and the color parameters, mastering-display metadata and, where present, MaxCLL and MaxFALL. HDR10+ adds ST 2094-40 dynamic metadata. [BT.2100](https://www.itu.int/rec/R-REC-BT.2100-3-202502-I/en), [ST 2086](https://pub.smpte.org/pub/st2086/st2086-2018.pdf#page=4), [ST 2108-1](https://pub.smpte.org/doc/st2108-1/20180830-pub/st2108-1-2018.pdf#page=7), [ST 2094-40](https://pub.smpte.org/doc/st2094-40/20200409-pub/st2094-40-2020.pdf), [HDR10+ Technologies, December 2025](https://hdr10plus.org/wp-content/uploads/2025/12/HDR10_Ecosystem_updated_Dec2025.pdf#page=8). |
| Dolby Vision | Dolby describes the full base-layer and enhancement-layer alignment required for profile 7. Check both minimal (MEL) and full (FEL) enhancement-layer samples. [Dolby Vision profiles](https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_dovi_profiles_public.html), [profile notes](https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_notes_profile_public.html). |
| Dolby Atmos and DTS-HD Master Audio | Atmos can be carried by lossless Dolby TrueHD or lossy Dolby Digital Plus. DTS-HD MA uses the DTS lossless extension (XLL). Test these as distinct tracks. [Dolby Atmos for home theater](https://professional.dolby.com/siteassets/tv/home/dolby-atmos/dolby-atmos-for-home-theater.pdf#page=12), [ETSI TS 102 366](https://www.etsi.org/deliver/etsi_ts/102300_102399/102366/01.04.01_60/ts_102366v010401p.pdf), [ETSI TS 102 114](https://www.etsi.org/deliver/etsi_ts/102100_102199/102114/01.05.01_60/ts_102114v010501p.pdf). |
| Navigation | The BDA overview describes HDMV, Interactive Graphics (IG), Presentation Graphics (PG) and BD-J. [BDA navigation overview](https://us.blu-raydisc.com/wp-content/uploads/sites/2/2019/09/bdj_gem_application_definition-15496.pdf#page=19). |

The public codec and transport specifications describe parts of the authoring path. The disc-specific PES signaling,
AC-3 companion timing for TrueHD, buffer constraints and UHD BDMV extensions need their own evidence. See
[audio tracking issue #74](https://github.com/mOqOm/DiscCraft/issues/74) and
[UHD tracking issue #75](https://github.com/mOqOm/DiscCraft/issues/75).

## Inspect a source and an authored image

Use accessible, unencrypted test media. Substitute your own paths for `source.mkv` and `disc.iso`. The external commands
below were checked with FFmpeg 8.1.1 with libbluray, dovi_tool 2.3.4 and hdr10plus_tool 1.7.2.

```text
ffprobe -v error -show_streams -of json "source.mkv"
ffprobe -v error -show_streams -of json "bluray:disc.iso"
ffprobe -v error -select_streams v:0 -read_intervals "%+#64" -show_frames -show_entries frame=best_effort_timestamp_time,color_transfer:frame_side_data -of json "bluray:disc.iso"
disccraft-cli check-disc --json "disc.iso"
```

With a libbluray-enabled build, `bluray:` opens the image for stream inspection. Pass `-playlist N` before the input to
select a specific playlist when comparing a multi-title disc. Record which video index and PID carry each layer.

For a short metadata spot check, the following example assumes a separate enhancement layer at the second video index.
Use the mapped video stream containing the RPU for other layouts. Write the temporary files to a local working directory.

```text
ffmpeg -v error -i "bluray:disc.iso" -map 0:v:0 -c:v copy -frames:v 64 -f hevc base.hevc
ffmpeg -v error -i "bluray:disc.iso" -map 0:v:1 -c:v copy -frames:v 64 -f hevc enhancement.hevc
hdr10plus_tool extract -i base.hevc -o hdr10plus.json
dovi_tool extract-rpu -i enhancement.hevc -o rpu.bin
dovi_tool info -i rpu.bin -s
```

A short probe establishes what is present in that window. For a preservation claim, perform the comparison over the
complete authored range, including clip boundaries.

## Acceptance checks

| Case | Check on the authored output |
| --- | --- |
| HD AVC or UHD HEVC | Compare profile, resolution, scan, frame rate, bit depth, color and the intended picture payload. Account for remux framing and repeated headers when comparing elementary streams. Check A/V sync and clip and chapter boundaries. |
| HDR10 and HDR10+ | Compare static metadata and the ST 2094-40 payloads at the corresponding displayed frames. Exercise HDR10+ alone and an image carrying both HDR10+ and Dolby Vision. Check the HDR10 fallback. |
| Dolby Vision | Compare the base layer, enhancement layer and RPU for profile 7 MEL and FEL, including temporal alignment. Exercise profile 8.1 input without an enhancement layer and confirm that it cannot silently produce a profile 7 export. |
| TrueHD Atmos | Compare the TrueHD access units, including the Atmos extension. Validate the AC-3 companion's placement and timing in the M2TS. A separate AC-3 track in an MKV is only an input observation. Include a title ending early enough to exercise detection of truncated audio. |
| Dolby Digital Plus Atmos and DTS-HD MA | Compare the E-AC-3 payload and Atmos extension, and the DTS core and XLL payload for DTS-HD MA. Check channel configuration, sample rate, timing and the entire intended audio range. |
| Disc and menus | Check BDMV references, playlist and clip structures. Use a separate player to exercise chapter jumps, audio and subtitle selection, pop-up menus and title resumption. For a physical playback claim, verify the indicated HDR mode and audio bitstream format on a compatible player, display and receiver. |

## Baseline observations

With alpha.28, one of ten tested reference images passed the native HDMV structure check. Four HD images reported
unsupported BD-J titles. Five UHD images reported unsupported index and movie-object versions. Direct inspection on
three of those UHD images found `INDX0300` and `MOBJ0300`.

Independent stream probes confirmed HDR10+ on a base HEVC stream and profile 7 MEL RPU on a separate HEVC stream of
the same UHD image. A separate HDMV reference image contained two DTS-HD MA tracks and passed the structure check.
TrueHD Atmos was confirmed in MKV inputs, and Dolby Digital Plus Atmos was confirmed in M2TS streams inside images.

DiscCraft's alpha.28 Blu-ray import extracts the DTS core or available AC-3 companion from the respective HD tracks
and refuses HEVC playlists. See [the alpha.28 import code](https://github.com/mOqOm/DiscCraft/blob/v0.1.0-alpha.28/crates/engine/src/commands/bluray.rs).
These observations cover the source streams and the structural reader. Full export preservation and physical playback
remain separate acceptance checks.
