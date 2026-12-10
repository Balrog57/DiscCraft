English | [日本語](CHANGELOG.ja.md)

# Changelog

What changed in each version of DiscCraft. The files for each system are on [GitHub's releases](https://github.com/mOqOm/DiscCraft/releases).

## 0.1.0-alpha.28 (2026-12-10)

### Picture quality

- MPEG-2 quality (DVD and Blu-ray MPEG-2) raised: the difference from the predicted picture is quantized more coarsely the finer the detail (the matrix travels in the disc's video). At the same bit rate the loss against the source is about 0.9 points smaller on average
- One-pass VBR MPEG-2 (DVD and Blu-ray MPEG-2; the default rate mode) shares the bits as two-pass does: a hard scene takes more of them than an easy one, and the video ends within about 1 % of its target size (it had ended up to 6 % under it). At the same size the loss against the source is about 0.9 points smaller on average (up to 2 points), half the gap to two-pass. Two-pass and CBR are unchanged ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- One-pass VBR MPEG-2 (DVD and Blu-ray MPEG-2) first looks quickly over the whole clip, so it knows how hard the pictures still to come are and keeps bits for a hard scene before it arrives. At the same size the loss against the source is about 0.8 points smaller again on average (up to 1.7 points), about 0.1 point from two-pass. The conversion takes about 1.5 times as long as before (HD video made into a DVD about twice as long, nearly as long as two-pass). Two-pass and CBR are unchanged ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- Blu-ray H.264 on the processor: in one pass an I picture is quantized by what its content costs the P pictures that copy it, and still detail can be quantized finer. Calm, detailed footage loses up to about 1 point less against the source in one pass (about 0.5 in two passes); busy footage is unchanged ([#71](https://github.com/mOqOm/DiscCraft/issues/71))

### Blu-ray

- H.264 at 24 fps no longer goes onto a 1080p23.976 Blu-ray as it is, 0.1 % faster than the format (nor 30 fps onto 29.97, 60 fps onto 59.94). Only H.264 of exactly the format's frame rate goes on as it is; the rest is converted (from pull request #52 on GitHub)
- The **Disc** panel of an HD Blu-ray has **Keep source video** (stop the build instead of converting a clip that cannot go on as it is) and **Reject audio truncation** (stop the build when sound after the end of the video would be left off). Both are off at first (pull request #52 on GitHub, by Balrog57)
- Importing from Blu-ray brings a Dolby TrueHD sound track in as an audio track of the Dolby Digital (AC-3) it carries (it was left out). A TrueHD track without Dolby Digital in it is left out, with that reason

### Menus

- Placing a library picture in a menu no longer uses another picture of the same name and size already in the project (pull request #51 on GitHub, by Balrog57)

### Sound

- 96 kHz Vorbis in Matroska / WebM from tools that stamp the first two packets alike no longer starts 128 samples (about 1.3 ms) late (since 0.1.0-alpha.27)

### Conversion

- Converting with the graphics card's H.264 encoder (NVIDIA, through Windows Media Foundation) could, now and then, end DiscCraft with an access violation just after a clip was finished: the encoder was released while one of its own work items was still queued. It is now released only after that item has run (0.2 s per clip)

### Reading video

- A 4:3 or 16:9 SD AVI (Motion JPEG, uncompressed or DV) opens with the pixel shape its OpenDML header gives, instead of square pixels, so it no longer needs **Interpret Footage…** ([#83](https://github.com/mOqOm/DiscCraft/issues/83))
- SD ProRes whose frames leave the color matrix unsaid (as ffmpeg writes it by default) now has BT.601 colors, as its file description says; green had come out darker and red and magenta pinker ([#84](https://github.com/mOqOm/DiscCraft/issues/84))
- An MP4 or MOV cut short plays to the last picture it holds, including the pictures the decoder was holding back, and a fragmented one cut inside a fragment (PCM sound too) now opens, as long as what it holds ([#85](https://github.com/mOqOm/DiscCraft/issues/85))

### Documentation

- The picture and sound quality comparisons are one document (docs/quality.md; 日本語 docs/quality.ja.md)
- The picture quality comparison's MPEG-2 figures and DVD pictures are measured again with this version's conversion. Every row is better, and every DVD and Blu-ray MPEG-2 row beats ffmpeg's best settings
- The picture and sound quality PDF has a front page with its contents. The pictures in "Looking at the pictures" are shown one by one, each under what it is (the source, DiscCraft, ffmpeg defaults, ffmpeg best) and its figure, and each heading's part starts on the next page when it does not fit, so tables are not split
- The sound quality comparison has a table of the sound formats of DVD and Blu-ray with what DiscCraft makes, puts in as it is and cannot do for each, and a comparison of LPCM when PCM is chosen (−0.3 % for 44.1 kHz sound, 0 % for 24-bit sound, 48 kHz 16-bit sound the same as the source)
- The open issues and planned work moved to GitHub [Issues](https://github.com/mOqOm/DiscCraft/issues), one per item (in English and Japanese, with status and area labels; what is not planned is a closed issue marked "not planned"); docs/open-issues.md and .ja.md are gone

### Dependencies

- FilmCraft is FilmCraft itself again, not a fork: every fix the fork carried is merged upstream (Matroska PCM, FLAC and Vorbis placement #5682 / #5685 / #5717, H.264 4:2:2 and 10-bit #5761, AVI pixel shape #5816, SD ProRes colors #5817, MP4 / MOV cut short #5818 / #5827)
- craft-libs from its fork with two more media reader fixes sent upstream: VCD MPEG-1 program streams (#7300) and fragmented MP4 cut short (#7302)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. DTS-HD LBR sound is not imported; of Dolby TrueHD, the Dolby Digital it carries is
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, and MBAFF in 1080i H.264 with ffmpeg and NVIDIA's hardware decoder; not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.27 (2026-12-09)

### Sound

- Converted sound of five to eight channels (5.0, 5.1, 6.1, 7.1) now stays 5.1: Dolby Digital 3/2 with LFE at 448 kbit/s, on DVDs and Blu-rays. 5.0 gets a silent LFE; 7.1's back and side surrounds, and 6.1's back centre, go into the surrounds at −3 dB. A DVD title set to PCM gets six channels of LPCM (4.608 Mbit/s). Menu and slideshow sound stays stereo
- To turn 5.1 sound that an earlier version converted to stereo into 5.1, use **Revert to Original** on its source
- Vorbis sound in Matroska (`.mkv`) and WebM was shifted a little from packet to packet (0, 16 or 32 samples at 48 kHz), a rough tone. Fixed: it now matches ffmpeg's decode (FilmCraft's fork; upstream pull request #5717)

### Reading video

- H.264 in 4:2:2 and in 10 bits (High 4:2:2 and High 10, as some cameras record 10-bit 4:2:2) now shows its picture (8 to 10 bits, 4:2:0 and 4:2:2, interlaced too; MP4, MOV, MKV, TS). Before, it was imported but showed no picture. DVDs and Blu-rays get it converted to 8-bit 4:2:0 (forks of craft-libs and FilmCraft; upstream pull request craft-libs #7041)
- VP8, VP9, AV1, ProRes, Motion JPEG, PNG, FFV1, uncompressed and DNxHD video whose file gives its pixel shape (aspect) was treated as having square pixels, which put black bands above and below a 4:3 SD picture. Fixed (preview, conversion and motion menu backgrounds)

### Files cut short

- A Matroska file cut short (a copy or a download that stopped) opened at the length its header gives, the picture frozen and the sound silent after its content ended. It now opens as long as its content
- Converting an MP4 or MOV file cut short (a download that stopped, or a fragmented MP4 whose recorder stopped) failed with an error at the cut. It now opens as long as its content and converts up to the cut (the picture can stop a little before it: FilmCraft #5711)
- Converting an AVI whose recording stopped, or that is cut short (uncompressed video), failed with an error at its last, cut frame. It now opens as long as the frames the file holds whole
- A FLAC file cut short, and a Matroska file of sound alone cut short, opened at the whole recording's length from their headers, silent after the cut. They now open as long as their content

### Picture quality

- 1080i H.264 converted on the processor is now coded with MBAFF too: a frame whose fields move apart over much of the picture stays a field pair, and every other frame codes each pair of macroblocks as a frame or as fields, whichever costs less. About 0.5 dB better on a still background with a moving part, 0.02 to 0.07 dB where the camera moves. Those frames take 1.4 to 2 times as long to encode (craft-video's fork; upstream issue #7058 and draft pull request #7059)

### Documentation

- The picture-quality and sound-quality comparisons come with the release as one PDF per language (the sound after the picture, from a new page)
- Known issues: added what was reported to FilmCraft (reading VCD MPEG-1 #5699, AVI pixel shape #5708, the colours of SD ProRes that gives no colour matrix #5709, the last pictures of a cut MP4 / MOV #5711) and the upstream pull requests of the fork fixes above

### Dependencies

- craft-libs from a fork with H.264 4:2:2 and 10-bit decoding (#7041) and MBAFF for 1080i H.264 (#7059) added
- FilmCraft from a fork with H.264 4:2:2 and 10-bit, and the Matroska / WebM Vorbis sound placement fix (#5717), added

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, and MBAFF in 1080i H.264 with ffmpeg and NVIDIA's hardware decoder; not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.26 (2026-12-09)

### Sound

- AC-3 (Dolby Digital) conversion sounds far better. At 192 kbit/s stereo the loss against the source went from −29 % to −0.6 % on average (ffmpeg's AC-3: −1.8 %); a quiet piece that lost 51 % now loses 0.2 %. Short transforms only where a sound starts, stereo coded as sum and difference, dither for bands left with no bits, a wider band at higher bit rates (work on craft-libs' craft-audio, used from a fork). Mono at 96 kbit/s uses the same encoder
- Sound not at 48 kHz (a CD's 44.1 kHz, DV's 32 kHz and so on) lost treble when it was made 48 kHz (for 44.1 kHz sound, 1.4 dB off 8 to 12 kHz and 4.9 dB off 18 to 20 kHz); fixed. Linear interpolation between two samples gave way to band-limited interpolation (scoring the same as ffmpeg's soxr at its highest precision). It applies to converted sound files, the sound of videos and the monitor
- Converting 5.1 or 7.1 sound threw away the surround channels when it was made stereo; fixed. The surrounds are mixed into their sides at −3 dB (ITU-R BS.775's Lo / Ro; the centre at −3 dB too, the LFE left out). The monitor plays it the same way
- Converting 16-bit sound (FLAC and others) made every sample above half scale 1 smaller; fixed. The values come through as they were
- Projects built with an earlier version get their AC-3 made again by the new encoder at the next build (quick: the converted sound is used as it is). For the 48 kHz, surround and 16-bit fixes to reach a source converted before, use **Revert to Original** on it
- Matroska (.mkv) PCM and FLAC sound had small overlaps and gaps at the joins of its blocks (for PCM every 64 ms at 48 kHz); fixed (FilmCraft's fork; upstream pull requests #5682 and #5685)

### Picture quality

- Blu-ray H.264 (CPU) quality raised again. From HD video, 8 Mbps (two passes) went from −9 % to −7.4 %, and 25 Mbps is −1.4 %. With this DiscCraft matches or beats ffmpeg's slowest settings on every row of the picture-quality comparison
- One-pass H.264 shares bits between P and B pictures by the GOP's real order

### Checking discs, and DVDs made by other tools

- `disccraft-cli check-disc` checks the structure of a built disc (a folder or an ISO): it lists broken references and ranges, and fails on errors (from GitHub #47)
- The same check runs when the preview of a built disc opens and on **Simulate**; the Build panel's **Result** shows how many problems of which kinds (**Copy Report**)
- DVDs made by other tools (Encore CS6, BurnSmith and others) open in the check and the preview: IFO values anywhere in the specification's range, a VMGM without video, title-set menus (VTSM), cell commands, the karaoke category (from GitHub #41)

### Menus and projects

- Check Project warns about buttons the arrow keys cannot reach, and about menus that only lead to other menus (a viewer cannot leave them) (from GitHub pull requests #39 and #40)
- Three menu presets in the library's General set: Marquee, Chapter Strip and Language Selection (from GitHub pull request #43)
- **Same as Source Frame Rate** on a video asset's right-click menu in the Project panel: sets the HD Blu-ray video to that source's frame rate (from GitHub pull request #44)
- One action (importing several files, for example) is one **Edit ▸ Undo**

### Subtitles and disc formats

- Subpictures: each field is read up to its own end, and a unit is written at an even size
- VobSub: each subtitle takes only the units that start between its own position and the next entry's (with a damaged .sub, the next subtitle showed at the time before it). A cut unit is no longer joined to the head of the next one
- Blu-ray PGS moved to DVD subtitles: overlapping objects are blended by their transparency (a subtitle under semi-transparent pixels was lost), and the total of an epoch's object pixels is bounded
- UDF: the numbers of Blu-ray's reserve volume descriptors, the order in a file entry's parent position, and DVD ROM content at 4 GiB − 1 byte follow the standards
- The system header of a DVD's NAV packs follows H.222.0 (the same bytes as Encore's VOBs)
- The preview of an MPEG-2 source no longer shows the B pictures after a splice (broken_link) that cannot be decoded right

### Reading sources

- DVCPRO HD (SMPTE ST 370, 1080i and 720p) is read
- Importing from Blu-ray: an Ultra HD Blu-ray's HEVC playlist shows **HEVC video (Ultra HD Blu-ray) is not imported** in the list, and importing it is refused for that reason (from GitHub pull request #46)

### Documentation

- A sound-quality comparison (English and Japanese), also as PDFs with the release: AC-3 conversion and the conversion of sound not at 48 kHz, against the source and ffmpeg (Google's ViSQOL)
- The picture-quality comparison (English and Japanese) comes with the release as PDFs. "Looking at the pictures" puts the source, DiscCraft and ffmpeg side by side on CC BY 4.0 footage (SVT's Open Content Video Test Suite 2022)
- Playback compatibility: how to check menus in other players, and the results from GitHub #41
- Known issues: interlaced H.264 described as it works now (only per-macroblock switching, MBAFF, is left)

### Dependencies

- craft-libs and PhotoCraft at their 2026-12-08 main (the fork keeps the fixes of pull requests still open and the AC-3 work). egui at c4550042
- FilmCraft from a fork with the Matroska sound placement fixed (the pull requests above)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.25 (2026-12-06)

### Picture quality

- DVD and Blu-ray MPEG-2 conversion reworked: coefficient levels chosen by bits and error (trellis quantization), the number of B pictures chosen by the picture's motion, a B picture's two motion directions refined together, open GOPs for the regular GOPs of a DVD (the GOPs at chapters and layer breaks stay closed), and two passes that land right on the target bit rate
- Two-pass VBR coded I pictures the coarsest and B pictures the finest; fixed. One-pass VBR did not use its target bits; fixed too (with the same nonlinear quantizer as Encore)
- **Use Maximum Render Quality** now resizes with a sharp filter (Lanczos) and is on by default (for the assets of existing projects too). HD video made into a DVD comes out much clearer for a few percent more time. Slideshow photos and menu backgrounds and pictures are scaled down with the same filter
- Interlaced video made progressive (720p, 1080p, film DVDs and so on) is deinterlaced by the motion seen in the frames around it: no comb-like stripes where things move
- Interlaced video whose height changes while it stays interlaced (1080i to DVD, 480i to 1080i) is made into pictures at its two fields' moments, resized, and put back into fields. Fine detail stays where nothing moves
- Interlaced MPEG-2 chooses frame or field DCT and prediction for each macroblock by the actual error and bits
- Blu-ray H.264 (CPU): the drop in quality at the start and right after each I picture is fixed, and two passes, quantization, the macroblock tree and a B-pyramid raise the quality. In 1080i, frames with motion are coded as field pairs
- Measured on detailed, hard-to-compress live action (the drop from the source taken as 100 %): a 7 Mbps DVD from HD video went from −14 % before this work to −4.5 %, a 7 Mbps DVD from 1080i video from −22 % to −12 %, a 1080i Blu-ray from SD 480i from −62 % to −30 %, and Blu-ray H.264 (8 Mbps, 2-pass) from −21 % to −9 % (Encore CS6 with the same settings: −12 %). DVDs and MPEG-2 Blu-rays match or beat ffmpeg's slowest, best settings
- 16:9 sources of DVD size were scaled again, with black added above and below, when only their way of counting pixels (704 or 720 wide) differed; fixed
- Interlaced H.264 in MP4 / MKV with the bottom field first was taken as top field first; fixed

### From testers' reports

- Joining Matroska (.mkv / .webm) videos made a clip about 5 s longer at the end; fixed. With sound longer than the picture, or times that do not start at 0, the whole file's length was used instead of the picture's
- Stalls while working on the timeline: with MPEG-2 sources that go on the disc as they are (.mpg / .m2v and so on), making a timeline, adding a clip or trimming read the whole file each time (about 2 s for 400 MB, some 20 s for 4 GB). It is now read once in the background when the file is opened, and the result is kept. Stopping playback also waited for a player still opening a long file; fixed
- A pause of about 0.3 s after every edit is gone (the capacity estimate, the check and the transcode status are worked out in the background)
- A rewritable disc that holds data (BD-RE and the like) is erased first when it can be, and the room on a disc written over also counts the capacity the drive reports (not yet tried on a real BD-RE)

### Reading sources

- In Matroska files of formats DiscCraft decodes itself (FFV1, PNG, H.263 and so on), about half the frames showed the frame before them at 29.97, 23.976 and similar rates; fixed
- FFV1, H.263 and Theora sources are read in the colors their container states (Matroska, MP4 / MOV: BT.709 or BT.601, and the range)
- Conversion inside an NVIDIA graphics card (when turned on in Preferences) now also takes H.264 and HEVC in transport streams (.m2ts / .ts / .mts), and interlaced sources going to 1080i of the same height and rate

### PSDs and menus

- A PSD or layered picture is read once until its file changes (it was read again for every subpicture made)
- The window keeps going while a PSD is read for importing, placing, or after editing in PhotoCraft (the status bar says "Reading ‹name›…")

### Building and jobs

- A build that is stopped or fails leaves no half image under the image's name and keeps the image an earlier build made. When writing an ISO / DDP image fails, the work folder beside it is removed too
- A disc folder whose ROM content copy ended part way does not look finished
- **Simulate** works with ISO and DDP images too
- A project's transcode cache follows it when **Save As** saves it under another name or place (during a build, once the build ends). The cache of a project not saved yet is taken over at the first save
- A build does not start while Transcode Now or Render runs. An update waits until builds and transcodes are done. Closing, opening or creating a project while a job runs asks whether to stop it first. **File ▸ Exit** closed even while a disc was being written; fixed

### File names

- With long names near 255 characters, the names added to them (`.files` and so on) overflowed and builds or saves failed; fixed
- An output path that is a file or folder of the same name, or a name ending in a period or space, is refused before the build, naming it
- A volume label made from a Japanese name keeps its Japanese on UDF, and on ISO 9660 becomes readable, with full-width letters and digits turned into ASCII (`DISC_<date>` when nothing is left). The same goes for ROM content's ISO 9660 names
- ROM content names too long for the disc (128 or more Japanese characters) are refused before any conversion starts, naming the file

### Stability

- Reading damaged files could crash; fixed for DV (a frame whose header names the other system), VobSub .idx files (huge times, stream numbers, positions) and PGS picture sizes. Reading a VobSub with many timestamps could stall for over a minute; fixed
- Places that could make conversion on an NVIDIA card crash now and then were fixed (the decoder's surface count after a repeated sequence header, and when the driver is unloaded)
- Past 800 clip pictures on the timeline, the least recently drawn are dropped instead of all of them
- Tests now feed large numbers of damaged sources, subtitles, disc structures and project files; the three crashes above were found this way

### Documentation

- The manual (chapters 5, 14, 18, 23, 25 and 26) and the user guide: the default and the filter of Maximum Render Quality, interlaced video, what the graphics card converts, the reading notice, and the questions asked while a job runs

### Dependencies

- craft-video / craft-media / craft-audio come from the fork with the H.264 encoding work (craft-libs pull requests #5351 and #5470, and the update of #2537). winit is now the version paired with egui (the Linux build had stopped)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.24 (2026-12-04)

### From a tester's report: Blu-ray pop-up menus

- The first time a Blu-ray pop-up was opened in the Project Preview, the picture stopped for almost 2 seconds. Fixed (the pop-up's pages are made ready ahead, apart from the screen)
- After a report that opening the pop-up in PowerDVD, playing the ISO, stopped the video for a moment, a Blu-ray is now made as Encore CS6 makes it: the playlist's audio mixing flag, `id.bdmv` in the `CERTIFICATE` folder, the button chosen when a pop-up turns its page, the menus' language, the clips' times (starting at 600 seconds), the clip information's empty extension data, the video fields of `index.bdmv`, and the resume flag of every movie object
- In titles longer than 99 minutes, the video clock (PCR) went back to 0 partway. Fixed (it could disturb the playback of long films)

### Build intermediate data

- For a saved project, converted assets are kept beside the project file in `<project name>.cache` (a folder each for DVD and Blu-ray). The destination gets only the disc, and folder and ISO builds use the same conversions. An existing project converts again at its first build (a project not saved yet keeps them in `disccraft-cache` at the destination, as before)
- When a build goes through, the conversions it did not use (made before a setting changed, or of assets taken out of the project) are removed from the cache. Nothing is removed from a shared cache named with `--cache`
- Once an ISO or DDP image is written, the `BDMV` / `VIDEO_TS` folder it was made from (as large as the image) is removed
- The Monitor's **Open Build Output** plays an ISO or DDP image by reading inside it
- Small caches kept in the temporary folder lose what has not been used for a month

### Screen

- While the Monitor did not show a timeline, every Enter that committed a field and every arrow key pressed outside one put "preview.key: preview is not open" in the status bar. Fixed. With the preview open, too, the Enter that commits a field no longer reaches the remote
- Each new window of a PSD menu read the PSD's layers again, which took several seconds or more for a large PSD. They are read once and kept
- Library ▸ **Add Items from Files…** did not turn the files into items while the Library tab was hidden behind another tab of its dock, until the tab was brought back. They are taken in while it is hidden

### Quality

- The tests that operate the window by themselves reach further (text and pictures of a menu selected, dragging the menu tools and routes, dropping files, confirmation dialogs, writing metadata and more). The three screen problems above were found by them
- The tests no longer leave anything in the temporary folder

### Documentation

- Manual (13.2, 14.6, chapter 25) and user guide: previewing a built image, where converted assets are kept and how they are tidied, the folder next to an image

### Dependencies

- craft-libs to its version of 2026-12-04 (it includes a fix to the end code of program streams), and egui with it

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Writing to a rewritable Blu-ray (BD-RE) that holds data can stop with "not enough space" instead of erasing it first (a tester's report; to be fixed in the next version)
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Importing a PSD while a build or a transcode runs in the background can take a few seconds (PhotoCraft's reading of a PSD slows down on a busy machine; reported to PhotoCraft)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.23 (2026-12-03)

### From a tester's report: a crash

- In the results of **Check Project**, opening the "n errors" of an item with two or more problems crashed DiscCraft (0.1.0-alpha.21 and alpha.22). Fixed

### Locations

- A relative path such as "discs" in a new project's **Location** was made in the folder DiscCraft was started from (such as a shortcut's working folder). It is now made inside your Documents folder
- The same happened with a relative path in the Build panel's **Destination**. It is now made inside the folder of the faint-text location (next to the project)

### Screen

- With the Disc and Properties panels' columns collapsed to icons and both opened, their two First Play pick whips were taken as one control. Fixed

### Quality

- New tests operate every control of the window by themselves, for each of 8 kinds of selection (a PSD menu with pages among them): click, double-click, right-click, drag, keys and the wheel. Others give every automation command hostile values. The location and pick whip problems above were found by these tests

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Importing a PSD while a build or a transcode runs in the background can take a few seconds (PhotoCraft's reading of a PSD slows down on a busy machine; reported to PhotoCraft)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.22 (2026-12-03)

### From a tester's report: fields and undo

- The **Name** and **Button text** in Properties are applied with Tab or a click elsewhere, without Enter (until now they were lost unless Enter was pressed). Selecting another button or item at once still gives the text to the one you were typing for
- Once Enter applies a field, the field lets go of the keyboard and Ctrl+Z undoes the change (until now it only took back the text in the field, and the change could be undone only from the Edit menu). After Tab moves to the next field, Ctrl+Z / Shift+Ctrl+Z are Undo / Redo as long as nothing is typed there. After an undo the Name and Button text fields show the value as it is again
- With the Japanese input method, the Enter that confirms a conversion does not apply the field (the next Enter does)

### Converting on the graphics card (NVIDIA)

- With **Use the hardware encoder for HD H.264** (Preferences ▸ Memory), an NVIDIA card converts HD H.264 and HEVC (10-bit too) from MP4 / MOV / MKV on the card from decoding to encoding (the pictures do not come back to the processor). Converting 4K HEVC (10-bit) to 1080p goes from about 20 to about 400 frames a second
- Video of another frame rate, shapes that need black bands, 1080i discs, rotated video from a phone held upright, and HDR (HLG / PQ) and BT.2020 video are converted on the card too

### Importing from Blu-ray

- A Blu-ray's subtitles also come into a DVD project (as the DVD's four-color subpictures on the disc)
- A Blu-ray's DTS sound (DTS-HD as its core) is imported too and goes onto DVD and Blu-ray as it is
- A DVD could not be built from titles imported from an SD MPEG-2 Blu-ray: fixed

### Menus and PhotoCraft

- A button made from a PSD and moved, resized, turned or mirrored in DiscCraft takes that place and orientation in the PSD opened in PhotoCraft too (it stays that way when saved and read again)

### Automatic routing

- Encore's automatic routing was measured on 81 new pages (thumbnail grids with navigation, lists, two columns, circles, scattered buttons and more) and matched. The pages measured before (245) all still match. For example, a line put out by another button takes every line of the page with it, a row or column of only two buttons is a line only when one of them also lines up the other way, and a list lined up by its right or bottom edges is a column too

### Disc details

- Four details of the disc image (ISO) standards fixed (the UDF terminating descriptor, ISO 9660 names without an extension, files over 1 GiB, the UDF 2.50 metadata limit)
- Blu-ray subtitles and menu pictures of certain sizes made a segment over the standard's limit: fixed

### Screen

- The project check's problems are shown in the screen's language (18 kinds came in English)
- The folders used before for **Location** in New Project are in the **▾** menu beside the field (the list spread across the row and squeezed **Browse…** to "…")
- Screen readers read a tooltip's text as the description of its control

### Documentation

- The manual carries every word of the screen (buttons, choices, tooltips, messages, the check's problems)
- Manual (3.7, chapters 9, 19 and 26) and user guide: applying names and button text, Ctrl+Z after a field, turned PSD buttons, the ▾ for Location

### Libraries

- The Craft libraries (craft-libs, FilmCraft, PhotoCraft, EffectCraft, SoundCraft) brought up to their 2026-12-02 versions

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.21 (2026-12-02)

### Blu-ray pop-up menus

- Pop-up menus go on the disc the way Encore puts them there: the pop-up sits in a small clip of its own that the player loads before the title plays. The remote now brings the pop-up up when the title is played from a chapter, after a pop-up button jumps to a chapter, or when it resumes (until now only when the title was played from its start)
- How it was checked: its structure was compared with the Encore disc a tester sent, and the Blu-ray playback library libbluray loads the pop-up and selects its default button when the title is entered at chapter 3

### Documentation

- Manual (16.1, chapter 23) and user guide: the pop-up appears wherever the title is played from, and what to check when the remote does not bring it up

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.20 (2026-12-01)

### Interface and themes

- Themes (**Edit ▸ Preferences… ▸ Interface**): the appearance (System / Dark / Light) and a dark and a light theme (DiscCraft (Encore) or the themes the Crafting Apps share). The choice is shared with the other Crafting Apps
- Every color on screen follows the theme (timeline headers, the Flowchart, scroll bars and the rest)
- Drop-down lists, check boxes, radio buttons, buttons, number and text fields, color wells, tabs, context menus, dialogs and tooltips are now the same components as in the other Crafting Apps. Dialogs take Enter to confirm and Esc to cancel, and keyboard focus stays inside them

### Behaving as Encore does (tester reports)

- Copying and pasting a button carries its effects, text formatting, subpicture, PSD button set and name with it (its shape used to break)
- The Menus panel lists each menu on one row (no row per page); the button list below shows the buttons of every page with their page numbers
- Each timeline can have its own pop-up menu (**Pop-up Menu:** in the Properties panel). On Blu-ray, a pop-up did not appear with the remote unless the remote menu was the pop-up; fixed. The check warns about a pop-up no timeline opens
- An empty timeline can be made without choosing a video and filled later (**Timeline ▸ New Timeline** and the like). A video with sound goes in as video. A timeline left empty is an error in the check
- Sound dropped on an audio track is placed right after the last clip, not at the pointer (it could end up a frame off the video's cut)
- A timeline's chapter marker dragged out of the timeline and dropped on a menu button links that button to the chapter

### Project Preview

- The window now behaves as Encore's: it is the size of the disc's picture, cannot be resized or maximized, and zooms 100% or 50% (an HD Blu-ray shows at 1920 × 1080). It shrinks to fit when the screen is too small
- Maximizing or resizing the window no longer makes playback heavy

### Memory

- MPEG-2 video elementary streams (.m2v) are no longer read into memory whole: previewing a 5 GB title takes about 1.6 GB instead of about 7 GB
- Sound files (AIFF, AAC, MP3, MP2, AC-3, FLAC, Ogg Vorbis / Opus) are decoded as they are played instead of whole when opened: a 10-minute stereo file takes a few MB to a dozen instead of about 300 to 450 MB (FLAC about 60 MB). In one project with long soundtracks, memory right after opening went from about 2 GB to about 0.5 GB

### AI agents and command line

- Controlling a running DiscCraft (`disccraft --control`) now uses the mechanism the Crafting Apps share: it can send clicks, drags, wheel turns, keys and text, and open the Project Preview and press its remote. Use `disccraft-cli mcp --bridge` from the same version

### Dependencies

- craft-libs, FilmCraft, PhotoCraft, EffectCraft and SoundCraft brought up to date
- craft-libs' sound decoder (craft-audio) now comes from the same fork as the video crates, with fixes for an Ogg Vorbis seek that landed half a block late and an Ogg Opus seek that was inaccurate just after it (sent to craft-libs as pull requests)
- NOTICE now lists symphonia (MPL-2.0, unmodified), which decodes FLAC

### Documentation

- Manual: themes (chapter 18), copying buttons and empty timelines (chapters 6 and 9), a timeline's pop-up menu (16), dragging chapter markers (17), the preview's zoom (13), the check (12) and the glossary

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.19 (2026-11-29)

### Project Preview

- It can be shown full screen on another display. The screen icon at the left end of the control bar chooses **In This Window** or **Full Screen on Display n**. The control bar stays in the preview window; the arrow keys and Enter also work on the full-screen side, and Esc comes back
- It shows the disc's quality. A video already transcoded by a build or **Transcode Now** (a DVD's MPEG-2, an HD Blu-ray's H.264) is played; one not transcoded yet is made from the source as before, and the screen says which it shows
- On an interlaced disc (DVD, SD Blu-ray, 1080i) each field is shown on its own, 59.94 / 50 a second. The movement is the disc's, and no comb-like stripes appear
- The autosave read its folder on every frame, which could make playback uneven: fixed
- During playback, the parts beside the Monitor's time code shook: fixed (the digits now have the same width)

### Saving work and starting

- Autosave, and recovering the work after DiscCraft ended unexpectedly (Preferences ▸ General ▸ **Autosave**; every 10 minutes at first). The next start asks whether to bring back the unsaved work
- A log file and a record of unexpected ends (**Help ▸ Reveal Log Files…**)
- Double-clicking a project while DiscCraft is running opens it in that DiscCraft instead of a second one

### Conversion

- DVD conversion is faster: pictures are made without going through RGB, alongside the decoding, and the MPEG-2 motion search is lighter. A DVD from HD sources is 1.2–2.6 times as fast (a 4K source 67 → 177 frames a second, 1080p 208 → 442, 1080i 155 → 294). The quality is unchanged
- The hardware encoder (HD H.264) can weigh speed against quality (Preferences ▸ Memory ▸ **Hardware encoding**: Best Quality / Balanced / Fastest). Balanced, the default, is about 1.4 times as fast as Best Quality with nearly the same picture
- Pictures can also be scaled and converted on the graphics card (Preferences ▸ Memory; off by default). It is faster when a small source is enlarged to HD (12–26 %)

### What can be imported

- DV inside MXF
- DV's field order is read from the marks in its frames

### AI agents and the command line

- The running DiscCraft window can be driven from outside: start it with `disccraft --control <PORT>`, and `disccraft-cli mcp --bridge 127.0.0.1:<PORT>` runs commands, inspects the project and takes pictures of the window. Only this computer can connect, and only with the matching token
- **Changed:** `disccraft-cli mcp` does not start without the folders its tools may read (`--automation-read-root`) and write (`--automation-write-root`). Commands that name a file outside them, and projects that refer to one, are refused. Add these two arguments to an existing MCP registration
- The command line's environment variables `DISCCRAFT_HARDWARE_SPEED` (`quality` / `balanced` / `speed`) and `DISCCRAFT_GPU_CONVERSION=1`

### Security

- When PhotoCraft or DesignCraft was not found and a source or label was opened in its default app, a file with `&` in its name could run a command: fixed. Programs and scripts are not opened
- NVIDIA's encoder DLLs are loaded from the system folder only
- The tools that make the Linux AppImage are checked against fixed hashes before they are used
- A place to report vulnerabilities (SECURITY.md)

### Libraries

- The list of licenses that may be used is now ArtCraft's

### Documents

- The manual: full-screen and disc-quality preview (chapter 13), autosave and the hardware encoder's speed (chapter 18), driving the running DiscCraft and the folder limits (chapter 21)
- The development tools (`cargo xtask`) are published too

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.18 (2026-11-28)

### Interface

- The interface's typefaces are the other Crafting Apps' now: Inter at 12 px for Latin text (until now Encore's Tahoma at 11 px and MS UI Gothic), and the system's Japanese interface face (Meiryo UI and the like) for Japanese. The Project panel's columns are a little wider so that a duration is not cut off
- Panel docking and the menu bar run on the other Crafting Apps' new interface framework. A floated panel is an OS window, as in Encore, and can go outside the main window or onto another monitor (dragging its tab into a group docks it again). The tabs of a floated window also get the grip, the viewer's list of items and the outline of the panel in use. Switching to another app closes an open menu
- A viewer tab's ▼ has **Close** / **Close All** and the items opened in that viewer. **File ▸ Close** (Ctrl+W) does what ▼ **Close** does. A tab can also be dragged from its ▼ box
- The open and save dialogs are the other Crafting Apps' and no longer hold up the window while they are shown. Choosing **Save** when a project with unsaved changes is closed asks where to save, saves, and then closes
- Settings are kept in a `config.toml`, as the other Crafting Apps keep theirs: a write cut short leaves it intact, and the previous contents are kept as a backup. An older version's `workspace.json` is taken over at the first start and left in place
- **Help ▸ Check for Updates…** asks GitHub for a newer release and offers it. **Download** opens the release's page; a copy installed from the Linux AppImage, .deb, .rpm or Flatpak is replaced with **Update and Restart**. With **Edit ▸ Preferences… ▸ General ▸ Check for updates at startup** it checks at every start (off at first; DiscCraft contacts GitHub only then)

### Links and the pick whip

- The pick whip works as in Encore: a line runs from the handle to the pointer, gold over a destination it can link to and red where it cannot. Esc stops it, and it scrolls at a panel's edge. While dragging, the field it came from has a gold outline. It can be dropped on the Project panel, a flowchart box, a button in the Menu Viewer and a chapter marker
- Asset fields such as a background video, and the slideshow's audio list, have a pick whip too
- A link field's list has a heading for each kind, a mark on the current destination and a filter field. The ▶ menu has Cut / Copy / Paste / Delete, a submenu for each item, **Link Back to Here**, Last Menu, **Resume**, Stop and Specify Link…
- New link **Resume**: from a menu button or a menu's end action, it goes back to where the title was when the menu was shown (in the DVD Project Preview as well). The project check says so when it is used in a menu no title shows
- History names what was linked to what
- Dragging a box in the flowchart leaves the box where it is and draws a line, as in Encore, and links to where it is dropped; dropping the disc sets the first play. Dragging a button's route marks the button it will go to

### Menus

- A PSD button set is flipped and rotated with its button
- PSD layers above the button sets (a shadow or frame over the whole menu) are drawn over the buttons

### Blu-ray

- Parental levels are written to Blu-ray as well. A chapter's alternative video (versions for each age) works on Blu-ray, and the preview of a built Blu-ray shows the version for the level
- A playlist plays its items' titles one after another, so each title's parental level and age versions apply. The chapter keys go to a timeline's chapters, and chapter playlists play in their order. The preview of a built Blu-ray shows a playlist's item as that title
- VobSub (DVD subtitles) become Blu-ray subtitles (PGS). Forced subtitles stay forced
- 2.1, 4.1 and 6.1 channel WAV goes onto the disc as LPCM instead of being converted to AC-3
- Full-range and BT.601 HD H.264 is converted instead of being used as it is (players would show black and white at the wrong levels)
- 1080i H.264 can be encoded on an NVIDIA GPU (Blackwell generation); other GPUs leave it to the processor as before

### DVD

- Blu-ray subtitles (PGS) in an MKV become DVD subtitles

### What can be imported

- Subtitles inside a video: MP4 / MOV text subtitles, and VobSub in MKV and MP4. A VobSub without a color table gets default colors
- Subtitle files: ASS / SSA (Shift_JIS too), SCC, MCC, EBU STL, TTML / DFXP and SAMI
- Video: FFV1, H.263, Hap, 10-bit RGB (r210 / R10k), Theora (MKV and `.ogv`), PNG frame video and 3GP
- Sound: Dolby Digital Plus (E-AC-3) `.eac3` / `.ec3`. An `.ac3` that holds E-AC-3 is converted to AC-3 for a DVD
- A file's kind is told from its contents, not its name

### Project check

- A timeline in a playlist is no longer reported as unreachable (playlists, chapter playlists and slideshows are followed too)

### Automatic routing

- In the seven sets of Encore menus that are measured, every automatic route now goes where Encore's does

### Conversion

- SD, full-range, 10-bit and 4:2:2 sources also go to the encoder without a trip through RGB (a hardware encoder no longer waits)

### Command line

- The MCP server of `disccraft-cli mcp` is built on the other Crafting Apps' parts. Its tools and results are as before

### Libraries

- FilmCraft, PhotoCraft, EffectCraft, SoundCraft and craft-libs are at newer versions

### Documents

- The manual's pictures were taken again with the new typefaces and screens, including the pick whip, the link list and ▶ menu, PSD button sets and the update check in Preferences

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.17 (2026-11-26)

### Menus

- Video thumbnail buttons in a menu made from a PSD are fixed. The button sets' artwork (the `(%)` video frame and the text) was drawn into one picture of the page, so moving or resizing a button left its frame and text behind, away from the video. As in Encore, a button set's artwork now moves and scales with its button (in motion and pop-up menus too)
- A PSD edited in PhotoCraft and taken back in kept the offsets the frame and the text had been given in DiscCraft before, so they were shifted again from their new place: fixed, they follow the PSD's layers

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved or resized in DiscCraft is still at its old place in the PSD when the menu is opened in PhotoCraft, and a PSD button's artwork does not turn when the button is rotated

## 0.1.0-alpha.16 (2026-11-26)

### Interface

- The Japanese interface now reads as the other ArtCraft Crafting Apps do: the words they share come from the Crafting Apps' shared translations (craft-i18n), and DiscCraft's own were translated again from the plain meaning of the English (エンドアクション → 終了時の動作, 再生リスト → プレイリスト, 初期設定ボタン → 既定のボタン, アクティベート時 → 決定時, ヒストリー → 履歴, "名前 :" → "名前:" and so on). The manual's names of the screen and its pictures follow
- The menu bar is the one the other Crafting Apps use (craft-menu). The menus and their items are as before. Alt or F10 opens them from the keyboard, and the Japanese menus get access keys in the form "ファイル(F)". On Windows About is last in Help and Preferences last in Edit. The display language is chosen in **Edit ▸ Preferences… ▸ Interface** (Window ▸ Language is gone; on macOS it is in the app menu). On macOS the menus are in the system's menu bar
- **Edit ▸ Undo / Redo** and **History** name the step in the English interface too ("Undo Add Button")
- **Help ▸ DiscCraft Help…** opens the chapter manual on GitHub. Resting the pointer on a Help item no longer shows the address it opens

### Command line

- The commands' names and groups, the parameter notes for agents, `disccraft-cli inspect` and the build's result are in English

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.15 (2026-11-26)

### Documents

- A user manual in chapters with pictures of the screen, in English and Japanese: `docs/manual/`, with a tutorial that makes a DVD with a menu from start to finish, a chapter on disc labels and a glossary with an index. Each chapter opens with what it lets you do, and the finer points sit in boxes of their own. The pictures are taken by DiscCraft itself, so they can be taken again for another language or a changed screen. The release also carries the manual as a PDF, one in English and one in Japanese (`disccraft-<version>-manual-en.pdf` / `-ja.pdf`)

### DVD

- The layer break of the last DVD-9 image built from a project is kept in the project and saved with it: the Build panel's Layer Break group shows it after the project is opened again, and writing that image to a dual-layer disc takes it even without the note beside the image

### Project Preview

- The Project Preview opens a disc whose menu buttons overlap, as Encore's does (the build still refuses it); before, it did not open and the status bar showed the check's errors as a raw dump
- The Project Preview looks more like Encore's: it starts at 100 % (the picture at its own size in the middle, not stretched to the window), the magnification sits under a screen icon, the box of what is playing shows three rows with icons (the menu or title, the button or chapter, still / motion or the time), Title and Menu are picture buttons, and the remote's arrows and Enter are one round pad

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## 0.1.0-alpha.14 (2026-11-25)

### Importing from Blu-ray

- In a Blu-ray project, the disc's subtitles (PG) come in too, as subtitle tracks in the disc's languages. They are taken out of the disc after the timeline is made, while you go on working (the status bar shows how far). Where a playlist cuts a clip while a subtitle shows, the subtitle is carried to the cut's start and cleared at its end. A DVD project does not take them yet

### DVD

- The disc usage of a timeline of several clips counted its clips' own bit rates as the rate that fits the disc, its converted Dolby Digital sound eight times over, and that for its first clip only: fixed (a 3-hour timeline of 7 clips was estimated at 8,198 MB for its rates, now 7,670 MiB)
- In a timeline of several clips (a Blu-ray's playlist imported, for one), a chapter point or a manual layer break in the second or a later clip starts exactly at its frame, as one in the first clip does (before, it moved to the nearest picture group, up to 7 frames away)
- The clips of a timeline of several clips were converted with a maximum video bit rate that left no room for the sound (it stayed at 9.8 Mbps): through a long busy passage, the video and the sound did not fit the DVD's mux rate, and the build stopped with "mux rate exceeded" while multiplexing, after the whole conversion. The maximum is now 9.8 Mbps less the sound's rate (192 kbps for Dolby Digital), as for a timeline of one video, so such timelines are converted again at the next build

### Writing to discs (Windows)

- The Build panel's **Source** can be a **Disc image** made before, as in Encore, when the output is the disc: **Build** writes that image as it is, without building the project again, and the image stays. A DVD-9 image is written with the layer break noted beside it; one larger than a layer without that note is not written to a dual-layer disc
- A DVD+R DL (dual layer) is written by DiscCraft's own commands to the drive. On the first real disc, Windows' writing set the disc's first layer to half the image on its own, not at the layer break DiscCraft had given, and gave up when the drive was slow to answer (at 16 %, leaving a disc that cannot be used). Now the first layer stays at the layer break, the writing waits for a busy drive and goes on from where the drive says, and each step is recorded in `<name>.burnlog.txt` beside the image
- Command line: `disccraft-cli disc-info` prints what the drive tells of the disc in a recorder (a DVD+R's media ID, whether it is empty, open or finalized, its tracks and where the next write goes, a dual-layer disc's first layer), for finding out what a writing that failed left behind
- A DVD+R DL a writing stopped on calls itself blank, but its first layer stays fixed: DiscCraft tells it apart and does not write it (part of it may be written), and the Build panel's disc line says so. `<name>.burnlog.txt` also records the drive's name, the disc's media ID, what the drive says while it is busy, and what it says of a write that failed
- A DVD+R DL written at a speed chosen was verified at that speed at most (the speed asked of the drive holds for reading too), and on the inner part of each layer at about half of it: a DVD-9 written at 2.4x read back at about 1x, so that its verify would have taken longer than the writing. The drive is given its own speeds back once the disc is closed (another program read the same disc at 4 to 7x)

### Disc labels

- **File ▸ Create Disc Label…** (DiscCraft's own) makes the label for a printable disc as a DesignCraft document, to print on the printer's disc tray: the disc's face 120 mm square, the printable ring (from 22 or 43 to 118 mm, as the disc's package says) as a path with a hole that a menu's background fills, so nothing is printed on the hole or past the edge, the disc's name and its named chapters as type, and guides that do not print (on a locked layer, so a logo or a track list pasted in later goes on the face and prints). Without DesignCraft, a PSD for PhotoCraft. Command line: `disccraft-cli disc-label`
- The disc label is linked to the project and kept when the project is saved, with its path relative to the project, so a project moved or copied together with it still finds it. **File ▸ Open Disc Label** opens it again in DesignCraft. The **Create Disc Label** dialog shows the project's label and opens it, links another file (or a label made beside the project before labels were linked), or unlinks it. Command line: `disccraft-cli disc-label … --link`

### Screen

- The disc usage counts what multiplexing adds to the video and sound (about 2 %; it was left out, so the bar showed more room than there was), shown orange in the bar and as its own part of the line under it, as the DVD-ROM content is green. A DVD9 with a manual layer break shows each layer (layer 0 up to the break, at most 4,076 MiB; layer 1 no more than layer 0) and the room left on each, and the project check warns when a layer would be too full
- While a build or a disc writing runs, the **Build Progress** dialog sits in the middle of the window, as in Encore, and the rest of the window cannot be used until it ends (the Build panel's settings, the menus and the keys could be used before, the recorder's **Refresh** among them, which asks the drive while it writes). It shows a bar for each thing the build is doing (the clips are transcoded side by side), and so does the Progress panel; they showed only the last one heard from. **Cancel** stops a build (what is transcoded stays for the next build). A writing shows its step, the time left at its pace, and **Stop** (stopped while the disc is verified, it says that the disc is written and closed but not verified; it said "Writing stopped")
- The window can be minimized while a build or a writing runs: on Windows its taskbar button shows how far it is (a moving bar while a build runs, the share written or verified while a disc is written, red when it failed), and lights up when it ends while the window is not in front
- A build that fails says why in a dialog (**Copy** puts the error on the clipboard). The Build panel used to go back to its settings without a word, the error only in the status bar and under Result at the panel's foot
- Sizes are shown in MiB and GiB, named as they are counted (1 MiB = 1,048,576 bytes): the usage bar, the disc's free space, the build's result and the Properties said "GB" or "MB" for them. A custom disc size is entered in GiB. The command line's build result and project summary say MiB and GiB too
- The buttons of the dialogs are drawn as in the other Craft apps' dialogs: round ends, the default answer (OK, Yes, Create, Close…) filled blue, the others an outline. The Welcome screen's buttons too
- Preferences is laid out as in the other Craft apps: a title bar, the categories in a framed list whose chosen row is shaded across, the labels in a column so that every field starts at the same place, the notes under the fields in small dim type, and the Media and Menus settings in titled groups

### Conversion speed

- Several clips converted side by side for a DVD no longer hold each other up: each picture's work (scaling, color conversion, the encoder's slices) runs on one shared set of threads instead of new threads for every picture, and the programs reuse the memory of the pictures. Five clips at once convert 1.8 times as fast (they used about half the processor), one clip alone 1.3 times
- The clips of a timeline of several clips (a Blu-ray's playlist imported, for one) are converted for a DVD side by side, each on a processor core of its own, before they are joined; they were converted one after another on one core (a playlist of 7 clips took as long as all of them in a row)
- Two-pass conversion also runs on the GPU (the hardware encoder): one pass, then, only when the size came out more than 2 % off the target, once more with the average corrected, so the size lands within about 1 % of the target. Four to six times as fast as two passes on the processor, at a picture as good or better
- A 4K or 720p source made into a Blu-ray's 1080p is scaled as it is too, without the round trip through RGB (4K to 1080p about twice as fast)
- In a Blu-ray's HD conversion, a source already at the disc's size and colors (1080p BT.709, a Blu-ray's own video for example) goes to the encoder as decoded. Encoding on the GPU is nearly twice as fast (114 to 218 frames a second), and on the processor about a fifth faster. The round trip of the colors through RGB is gone, so the picture also stays as it was

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## 0.1.0-alpha.13 (2026-11-24)

### Importing from Blu-ray (BD to DVD)

- **File ▸ Import ▸ Blu-ray…**: choose a playlist from a disc drive, a disc folder (one with `BDMV` in it) or a mounted disc image, and a timeline is made from it: the clips cut to the stretches that play, the chapter points, and an audio track for each sound stream (LPCM and AC-3, in the disc's languages). For turning a Blu-ray into a DVD
- The Blu-ray's menus come in too, as drafts of DVD menus (a BD and a DVD differ in how many buttons they have and where, so tidy them up after the import)
- Command line: `disccraft-cli bd-chapters <D: | disc folder | .mpls>` (the playlists and the chapters of the main one; also as `--json` or `--ogm`)

### Media that can be read

- Subtitles inside an MKV (text and PGS) come in as subtitle tracks
- A sound stream's language (an MKV's language tag, a TS / M2TS's language) becomes the audio track's language. The Blu-ray language codes cover every language
- A track that uses the second or a later sound stream shows its number in the clip's name

### Writing to discs (Windows)

- DVD+R DL (dual layer) is written with the layer change where the image's layer break is (not yet tried on a real dual-layer disc)

### Monitor and playback

- **Fast playback** (0.5× to 8×): J slower, L faster, K stop. Up to 2× the sound keeps its pitch (handy for finding where to put chapter points)
- The Monitor's controls are one bar, as in Encore. The current time can be dragged sideways a frame at a time, or clicked and typed. Home / End go to the start and the end
- Playback in the Monitor stuttered right after a project was opened, while the timeline's clip pictures were being made: fixed
- The video output's full screen is no longer covered by the taskbar

### Timeline and chapters

- Adding or moving a chapter made the button links and playlists that pointed at chapters move to another chapter: fixed
- Several chapters can be added to a chapter playlist at once
- The timeline looks like Encore's: the picture at each clip's head and chapter, file names with their extension, numbered chapter flags, finer ruler ticks, a playhead with a yellow head and a red line, and ◂ ▸ and eye in the track headers
- A new timeline's chapter 1 gets a poster frame, as in Encore (where something first shows when the start is black)
- A frame given in seconds sometimes showed the frame before it: fixed

### Menus

- A 16:9 DVD menu also carries the highlights for letterboxed viewing
- The Menu Viewer's bar is picture buttons in Encore's order. Normal / Selected / Activated go one at a time, as in Encore, and lay that state's subpicture over every button
- A menu with a video background sometimes stayed black in the Menu Viewer and in thumbnails: fixed
- The Library's kind toggles and actions are picture buttons as in Encore (a click shows that kind only, Ctrl+click adds or removes it)

### Flowchart

- Laid out and drawn as Encore's (link lines, tray, zoom, scroll bars, dragging, context menus). Readable with many links
- The pick whip links to chapter markers and menu buttons

### Screen

- All text in Encore's typefaces (Tahoma for Latin letters and digits, MS UI Gothic for Japanese; the Windows fonts are used)
- Fields, lists, group frames, panel menus (the ≡ at the right end of the tab strip) and the Build panel look like Encore's
- **Light appearance**: Preferences ▸ Interface ▸ Brightness switches between dark and light
- Errors, warnings and passes are told apart by a shaped mark as well as by color, so that every kind of color vision can tell them apart
- Progress is added to the upper right tabs
- Default names such as those of exports follow the display language

### Libraries

- FilmCraft, craft-libs, PhotoCraft, EffectCraft and SoundCraft updated to their latest versions

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound and subtitles are not imported
- Writing to discs is Windows only. Only DVD-R has been tried in a real drive; DVD+R (dual layer included), DVD-RW, DVD+RW, BD-R and BD-RE not yet
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## Earlier versions

The changes up to 0.1.0-alpha.12 are in the notes of each GitHub release ([v0.1.0-alpha.12](https://github.com/mOqOm/DiscCraft/releases/tag/v0.1.0-alpha.12) and the others).
