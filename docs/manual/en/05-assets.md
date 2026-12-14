# 5. Importing Assets

[Contents](README.md) · Previous: [4. The Screen](04-screen.md#4-the-screen) · Next: [6. Making Timelines](06-timelines.md#6-making-timelines)

> **In this chapter**
>
> - Import video, audio, images, and subtitles
> - Learn which files can be read and which are converted
> - Set conversion options for each asset

## 5.1 How to Import

- **File ▸ Import ▸ Asset…** (Ctrl+I)
- Drag and drop files into the window (dropping a folder extracts the media files inside it; up to 500 items at once).
  The status bar says what could not be imported.
  A DiscCraft project (`.dcproj`) dropped by itself is opened instead
- **File ▸ Import ▸ Timeline…** (Shift+Ctrl+T): Creates an asset and a timeline for each selected video file
- **File ▸ Import ▸ Slideshow…** (Shift+Ctrl+G): Creates one slideshow with the selected images as slides
- **File ▸ Import ▸ Blu-ray…**: Creates timelines from Blu-ray playlists (for example, when converting a Blu-ray to DVD
  or rebuilding menus). Select a disc drive, a folder containing `BDMV`, or a mounted disc image to see a list of
  playlists. The longest main playlist is selected by default.

  > **Details**
  >
  > - Clips are cut to the played range and arranged in order, with chapter points and audio tracks for each audio
  >   format (LPCM, AC-3), in the disc's order. Languages match those on the disc. DTS sound (of DTS-HD, its core) is
  >   taken out of the disc with the subtitles as a `.dts` and becomes an audio track that goes on the disc as it is
  >   (DiscCraft does not play it in the monitor). Dolby TrueHD sound is taken out the same way as a `.ac3` of the
  >   Dolby Digital (AC-3) it carries beside its own, and becomes an ordinary Dolby Digital audio track; a TrueHD
  >   stream without Dolby Digital in it is not imported, and the status bar says so. DTS-HD LBR is not imported; its
  >   name appears in the status bar.
  > - The audio and the subtitles are those of the playlist's longest clip. Audio that a short logo in front of it has
  >   not got starts after the logo (DTS cannot start partway: it is left out, and the status bar names it).
  > - Subtitles (PG) are imported as subtitle tracks. They are extracted in the background after the timeline is
  >   created and while you continue working (this can take a few minutes for discs in a drive). In a DVD project the
  >   build turns them into DVD subtitles (four-color pictures).
  > - A damaged playlist or clip information file is read from its copy in `BDMV/BACKUP`. A clip file that is cut short
  >   (its copy was not finished) is not imported, and the message names it.
  > - Encrypted discs cannot be read. Clips open in the background, so it may take about a minute for the picture to
  >   appear.
  > - **Make the disc's menu a menu too** (on by default): Uses the first menu displayed by the disc as a draft for a
  >   menu of the project. A still menu becomes a menu with that picture, a moving one a motion menu of the first 30
  >   seconds of its video and audio, with the disc's loops and end action. Lettering that the disc draws with the
  >   buttons becomes a picture over the background. Buttons that play something are placed in the same position,
  >   highlighted with the disc's highlight shape, and linked to that chapter, with the audio and the subtitles they
  >   choose as they play it, and **Auto Activate** where the disc has it. Buttons that only change settings (subtitles,
  >   commentary, pages) or open another menu are not placed. The disc starts from that menu, and titles go on to what
  >   the disc plays after them (the film after a button's transition, the next episode), or return to the menu. Adjust
  >   buttons manually or with an AI agent (MCP).
  > - The MPEG-2 of SD discs goes onto a DVD as it is, and its chapters start at its GOPs. Two chapters in one GOP
  >   appear in the project check.
- **File ▸ Import ▸ Menu… / Pop-up Menu… / Menu Page…** (Shift+Ctrl+I / Shift+Ctrl+K / Shift+Ctrl+U): Converts layered
  PSD files (or PhotoCraft `.pcraft` files) into menus. Only the menu appears in the Project panel (the PSD is part of
  the menu, not listed as an asset; deleting the menu deletes the PSD). Projects from previous versions that listed such
  PSDs as assets will convert to this format when opened.

### Large Files

You can continue working immediately after importing large videos spanning several hours (tens of GB in mkv or mp4).
While opening in the background, "Reading media…" appears in the status bar. Once open, length, dimensions, thumbnails,
and size estimates are filled in.

> **Details**
>
> - Length, dimensions, and thumbnails for files opened once are remembered, so you do not have to wait when reopening
>   that project (as long as the file location, size, and modification date remain the same).
> - For mkv (H.264), length, dimensions, and frame rate are read from the beginning of the file, so size estimates
>   appear immediately.
> - Monitor and menu images, and timeline clip images, remain empty until opening is complete. Monitor images decode in
>   the background, so they appear as soon as they are ready, even while dragging the playhead.

### Interlaced Video

Interlaced video from camcorders, recorders or editing software (1080i, 576i / 480i; MPEG-2, H.264, ProRes and others)
can also be read. If it matches the frame rate of the DVD, the two fields are kept separate when placed on the DVD,
preserving the smooth motion of the original. Progressive 59.94p or 50p video also keeps the smooth motion of the
original on a DVD or a 1080i Blu-ray. Film (23.976 or 24) and video of another frame rate than the disc's move evenly
too: no picture stays twice as long as the others.

> **Details**
>
> - H.264 can be decoded as field pictures or MBAFF frames, and images appear in thumbnails and the monitor.
> - Video with the same frame rate (NTSC: 1080i 59.94 or 480i; PAL: 1080i 50 or 576i) is scaled field by field and
>   recorded as interlaced in the original field order. Encoding predicts the two fields separately for moving parts
>   (with **Use Maximum Render Quality**, when the height changes, each field's moment is first made a whole picture,
>   with the frames before and after it, then scaled with the filter and woven back into fields: still parts take the
>   lines of both fields, so fine detail stays).
> - The same applies when converting to Blu-ray interlaced formats (1080i 59.94 / 50 and SD). Video where the bottom
>   field comes first remains as bottom-field-first.
> - 1080i Blu-ray can accept video directly without conversion if conditions are met (see "H.264 for Direct Inclusion in
>   HD Blu-ray" below).
> - Progressive video of about twice the disc's frame rate (59.94p or 50p footage from a camera or a phone) gives each of
>   the disc's two fields a frame of its own, so no frame is left out (on a DVD and on a 1080i or SD Blu-ray; not on a
>   film DVD).
> - Film (23.976 or 24) and other progressive video whose frames do not fill a whole number of the disc's (25p on an NTSC
>   disc, 29.97p on a PAL one) is also given to the disc's fields, each showing the frame of its own time. Film is shown
>   for three fields and two in turn (3:2 pull-down) on a 1080i 59.94 or NTSC SD Blu-ray and as the background of a
>   moving menu; on a PAL disc for two fields, and once every half second for three. (A film DVD holds the film's own
>   frames, and the player shows them by 3:2 pull-down.) Progressive video of the disc's own frame rate stays whole
>   frames.
> - Interlaced video of another frame rate than the disc's (50i on an NTSC disc, 59.94i on a PAL one) keeps its motion too:
>   each of the disc's fields shows the moment of the video's field at its own time.
> - Interlaced video made into a format that does not keep fields apart (a progressive Blu-ray, a film DVD), or into
>   another frame rate, keeps the field of each moment; the other field's lines stay where the frames before and after
>   show no motion and are filled in from the kept field where something moves, so no comb-like stripes of two moments
>   appear (720p 59.94 gets each field's motion).

### Video That Cannot Decode Pictures

Video that cannot decode pictures, such as MPEG-4 Part 2 (DivX / Xvid), can still be imported. During timeline playback,
audio plays, and the monitor shows a black screen with the reason, allowing you to place chapter points while listening
to the audio. However, for discs requiring conversion, the project check flags an error: "The picture cannot be decoded,
so the video cannot be converted for this disc." (This is known before starting the build).

### Transport Streams (AVCHD, Recorder Recordings)

Interlaced H.264 in `.m2ts` / `.mts` / `.ts` files can also be imported. Length, dimensions, and frame rate are read
from file timestamps and headers, and Dolby Digital audio goes directly onto the disc. Recordings joined into one file,
with `copy /b` for example, play in the order they were joined (those in program streams, `.mpg` / `.vob`, too). Where a
recording was paused, or packets were lost, for up to ten seconds, the last picture stays, without sound, until the recording
goes on. What comes after a longer gap follows at once, as a joined recording does. The timeline, the Monitor, and the
disc are alike.

> **Details**
>
> - Audio (Dolby Digital, LPCM, AAC, MPEG audio) is extracted from the file and placed in the media cache when first
>   needed. It plays in the monitor, and waveforms are displayed. Audio other than Dolby Digital is converted during the
>   build.
> - Pictures appear as described above and can be converted; chapter thumbnails are also generated.

### H.264 for Direct Inclusion in HD Blu-ray

H.264 in `.m2ts` / `.ts` / `.mkv` / `.mp4` / `.m4v` / `.mov` files goes onto the disc without re-encoding if it meets
all the following conditions (preserving picture quality and speeding up builds).

- Matches the Blu-ray video settings in the disc properties for size, frame rate, and scanning (1080i 59.94 / 50
  requires interlaced 1920×1080 at 29.97 / 25 fps; 1080p 23.976 / 24 and 720p require progressive). For 1080-line
  formats, camcorder (HDV / AVCHD) 1440×1080 also matches. The frame rate must be exactly the same (24 fps does not
  match 23.976, 30 fps not 29.97, 60 fps not 59.94: it would play 0.1 % fast, so it is converted).
- High or Main profile, up to Level 4.1, 4:2:0 chroma subsampling at 8 bits, and an average bitrate of 40 Mbps or less
- The disc's colors (the 16–235 range, and BT.709 for HD; full-range video, or HD marked as BT.601, is converted)
  for the entire file.
- The video starts no more than a second after the sound.
- The video is not marked to be shown turned (as that of a phone held upright is) or mirrored (as that of a phone's
  front camera may be): it is converted, the right way up and the right way round.
- The pictures stay the same size, shape, frame rate, and scanning from start to end (a broadcast can change on the way
  from 16:9 to 4:3). Otherwise the video is converted, each picture in its own shape. A clip trimmed to the part before
  the change goes onto the disc directly.
- For 1080i, the timeline contains only that single clip.

Recordings that start in the middle of a GOP or end in the middle of a picture (a broadcast recording, a file split by
its size) go onto the disc directly too. The first picture that can be shown stays on screen in place of those before it,
and the last one, cut short, is left out. Such recordings joined into one transport stream also go onto the disc directly
when each of them meets these conditions and their pictures have the same size, shape, frame rate, and scanning; their
bitrates and other settings may differ. The same goes for files whose video starts up to a second after the sound (an MP4
or MKV cut without conversion, for example).

An MP4 or MOV cut without conversion in the middle of a GOP (with `ffmpeg -ss … -c copy`, for example) hides the pictures
before the cut. Only the pictures from the cut to the start of the next GOP are converted, and the rest goes onto the disc
directly. With **Keep source video** on, the build refuses such a file.

Such clips go onto the disc directly even if trimmed. In and out points snap to the nearest start of a GOP (out points
to the end of the file too), and the file's own audio is cut to the same range. In front of a GOP that shows B-pictures
before its I-picture (open GOP), the out point is on the first of those, a few frames before the GOP's in point. Beside
another clip of the same file, a point also snaps to where that clip is cut: the two go onto the disc in one piece, with
every picture around the cut.

### HD MPEG-2 for Direct Inclusion in HD Blu-ray

MPEG-2 from HDV camcorders (1440×1080i) or broadcast recordings (1920×1080i, 1440×1080i, 1280×720p) also goes onto the
disc without re-encoding if conditions are met.

- Files: Transport stream (`.m2ts` / `.mts` / `.m2t` / `.ts`), program stream (`.mpg` / `.vob`), elementary stream
  (`.m2v`; read directly from the file, with only a small index in the cache).
- Matches the disc's Blu-ray video settings for size, frame rate, and scanning.
- Main profile at High or High-1440 level, 40 Mbps or less (whether frame pictures or broadcast recordings made of two
  field pictures per frame).
- The pictures stay the same size, shape, frame rate, and scanning over the part that plays (as with H.264, above).

> **Details**
>
> - Trimming works in GOP units (timeline trims snap to GOPs).
> - Recordings that start in the middle of a GOP (a broadcast recording, a file split by its size) go onto the disc
>   directly too. The first picture that can be shown stays on screen in place of those before it. The same goes for
>   recordings that end in the middle of a picture, which is left out, and for recordings joined into one file when each
>   meets the conditions and their pictures have the same size, shape, frame rate, and scanning.
> - On 1080i discs, 1920 x 1080 clips go onto the disc directly even when placed alongside other clips in the title.
> - HDV 1440 x 1080 clips go onto the disc directly if they outnumber the 1920 x 1080 direct-inclusion clips in the
>   title. That title is created at 1440 x 1080 (displayed as 16:9), and gaps with other clips are encoded at that size
>   (4:3 clips have black bars on the sides). Otherwise, HDV clips are encoded at 1920.

For matching files, the conversion status in the Project panel becomes **Don't Transcode**, and the size estimate uses
the file size. Audio handling remains as before (anything other than AC-3 and WAV is converted to Dolby Digital).
Non-matching files are transcoded. The reason appears when hovering over the asset's **Blu-ray Transcode Status** in the
Properties panel (e.g., "H.264 level is 5.1 (Blu-ray supports up to 4.1)", "Not H.264" for HEVC, differences in
size/frame rate/scanning, or average bitrate over 40 Mbps).

## 5.2 Supported Files

An asset's type comes from the first bytes of its file: a file with a wrong extension or none (an MP4 named `.dat`, for
example) is imported as what it is when its format is one DiscCraft reads (the video, audio and image formats below).
When the contents do not tell (subtitles, Craft documents, raw AC-3 or DTS streams, a file that is not found), the
extension decides. An MP4, MOV, 3GP, MKV, WebM, AVI or transport stream (`.ts`) with sound and no picture ("audio only"
downloads, voice recordings, radio recorded from television) is an audio file.

| Type | Extensions |
|---|---|
| Video | mp4, mov, qt, m4v, f4v, flv, avi, mkv, webm, mxf, m2v, mpv, m1v, mpg, mpeg, mpe, m2p, vob, vro, mod, m2ts, mts, m2t, ts, tod, dv, dif, ogv, 3gp, 3g2 |
| Audio | wav, ac3, eac3, ec3, dts, dtshd, dtsma, mp3, aac, m4a, m4b, mka, mp2, mpa, ogg, oga, opus, flac, aif, aiff, aifc, caf, w64, au, snd |
| Image | png, jpg, jpeg, jpe, bmp, tif, tiff, heic, heif, hif, avif, webp, gif, tga, psd, psb, pcraft, svg |
| Subtitle | srt, vtt, txt, ass, ssa, scc, mcc, stl, ttml, dfxp, smi, sami, idx (VobSub), sup (PGS) |
| Menu Design | psd, pcraft |
| Craft Documents | `.scraft` (SoundCraft session → audio), `.ecproj` (EffectCraft project → video), `.fcproj` (FilmCraft sequence → timeline) |

### Audio

WAV files at 16-bit / 48 kHz go in directly as LPCM; others (such as 44.1 kHz) are converted before inclusion. Sound
not at 48 kHz is brought to 48 kHz by a conversion that keeps the treble (band-limited interpolation). Converted sound
with five to eight channels stays 5.1: Dolby Digital 3/2 with LFE at 448 kbit/s (5.0 gets a silent LFE; the side and
back surrounds of 7.1 go into the two surrounds at −3 dB each, and the back center of 6.1 into both at −3 dB). Other
converted sound becomes stereo at 192 kbit/s. Menu and slideshow sound stays stereo, with the surrounds mixed into their
sides too (the center and the surrounds at −3 dB; the LFE is left out). The channels go to the speakers the file names
(the channel mask of a WAV or a FLAC, for example), else to the usual ones for their number. A recording whose sound
changes on the way (from stereo to 5.1, for example) has the channels of its largest part, silent where they are not
used. Sound that an older version converted to stereo
stays stereo until **Revert to Original** (**File ▸ Transcode**) lets the next build convert it again.

> **Details**
>
> - DVD: 24-bit and 96 kHz WAV files also go in directly as LPCM (96 kHz / 24-bit is limited to stereo. This uses 4.6
>   Mbps, reducing the video bitrate accordingly. If combined with direct-inclusion video exceeds the limit, the project
>   check notifies you). 20-bit WAV files are included as 24-bit. Some numbers of channels take more of the disc than
>   their bit rate says: five as much as 5.1, seven or eight nearly all that a DVD carries (0.2 Mbps are left for the
>   video). Use a 5.1 or a Dolby Digital file instead.
> - Blu-ray: WAV files at 16, 20, or 24 bits and 48, 96, or 192 kHz go in directly as LPCM up to 8 channels / 27.648
>   Mbps (24-bit / 192 kHz is limited to 5.1). Speaker placements include mono, stereo, front left/right plus center or
>   surround (one rear center, or rear/side left/right), 5.1, 7.0, and 7.1. Placements a Blu-ray has no layout for, such
>   as 2.1, 3.1 and 4.1, go on the 5.1 layout (missing speakers silent, a single surround in both surrounds 3 dB down),
>   and 6.1 (also 7 channels without specified placement) on the 7.1 layout (the back center in both back speakers 3 dB
>   down). Larger audio reduces the peak video bitrate (stream limit is 48 Mbps).
> - On PAL DVDs, 48 kHz MPEG-1 Layer II (`.mp2`, `.mpa`) also goes in directly. On NTSC DVDs and Blu-rays, it is
>   converted (NTSC players may not support MPEG audio).
> - The sound of old digital cameras, voice recorders and telephone recordings (G.711 µ-law and A-law, IMA and Microsoft
>   ADPCM) is read too, in a WAV file or as the sound of an AVI, MOV or MKV video. So is a WAV file that holds MP3 or
>   Dolby Digital.
> - A CAF file (sound from a Mac or an iPhone) can be PCM, AAC, MP3, Apple Lossless, G.711 or IMA ADPCM. Apple Lossless
>   and FLAC are read at 96 or 192 kHz too, in an MP4, M4A or MKV file.
> - A long sound file is not read into memory when it is opened: the part being played is decoded a little at a time.

On Blu-ray, a whole standalone FLAC track with a compatible 48, 96 or 192 kHz layout is decoded to LPCM without
resampling or downmixing. This covers 16- and 24-bit PCM output and layouts such as 5.1 and 7.1, within the
Blu-ray bitrate and RIFF WAV size limits. Other FLAC tracks (including tracks inside a video or edited tracks) use
the usual audio conversion. To have the build stop instead of converting a FLAC file on a timeline's audio track to
Dolby Digital, turn on **Require LPCM for FLAC** in the Disc panel ([16](16-bluray.md#require-lpcm-for-flac)). It does
not cover the sound of slideshows and menus.

When a video file contains multiple audio streams (such as a bilingual MKV), the timeline created from that file gets an
audio track for each stream (up to 8). See [6.4](06-timelines.md#64-tracks) for how to choose which stream each track
uses. If the file specifies stream languages (MKV Language, MP4 / MOV per-track language, TS / M2TS language
descriptors), the tracks adopt those languages and are included on the disc with them. For files where all streams are
English or no language is specified, they are treated as default values and no language tag is applied (tracks use the
disc's language).

### Camcorder DV

DV is read using DiscCraft's own decoder. Supported formats include AVI captured to a PC (Type 1 / 2), raw `.dv` /
`.dif`, QuickTime (`.mov`; exported from iMovie or Final Cut), Matroska (`.mkv`), and MXF (`.mxf`; P2 cards and the like).

> **Details**
>
> - Supported formats: NTSC (4:1:1), PAL (4:2:0), DVCPRO PAL (4:1:1), DVCPRO50 (4:2:2, 50 Mb/s). Aspect ratios 4:3 and
>   16:9. DVCPRO HD (100 Mb/s) is read too, as 1080/60i, 1080/50i, 720/60p and 720/50p: its horizontally squeezed
>   picture (1280 × 1080, 1440 × 1080, 960 × 720) is shown 16:9, scaled down for a DVD and kept HD on a Blu-ray.
> - For discs, conversion preserves the field order, read from the DV frames' own flag (usually bottom-field-first;
>   a top-field-first or progressive flag is followed).
> - Audio: Type 2 AVI uses its PCM stream. Audio within DV frames (Type 1 AVI, raw DV files) reads 16-bit (48, 44.1, 32
>   kHz) and 12-bit / 32 kHz. The second 12-bit audio channel (for dubbing), if recorded, becomes the file's second
>   audio stream. For DVCPRO50, CH3 / CH4 is the second stream. For DVCPRO HD, the pairs CH1 / CH2 to CH7 / CH8 are
>   the first to fourth streams.

### Photos and Images

Photos are shown in the colors their files say. An iPhone's photos (Display P3), those of a camera set to Adobe RGB and
pictures saved by Photoshop are converted so that they look the same in the disc's video, and they have the same colors
in slideshows and in menus.

> **Details**
>
> - Color profiles (ICC) are read from JPEG, PNG, TIFF, WebP, HEIC and AVIF files and from RGB Photoshop documents
>   (PSD). A camera's JPEG that has no profile and says Adobe RGB only in its Exif data is read as Adobe RGB too.
>   A PNG that notes its gamma, its primaries or a video's color codes in numbers is shown as web browsers show it.
> - CMYK pictures for print are converted by their profile; without one, they are taken as print on coated paper.
> - Photos taken with the camera held upright are shown upright (the Exif orientation of a JPEG or a PNG, the rotation of
>   a HEIC).
> - Panoramas and large scans can be used as they are: JPEG, PNG and TIFF files of up to 65,535 pixels each way and 640
>   megapixels, other pictures of up to 200 megapixels, and Photoshop and PhotoCraft documents of up to 8,192 pixels each
>   way. A photo of 24 megapixels or more is made smaller while it is read, if that leaves more pixels than the disc shows.
> - HEIC files (`.heic`, `.heif`, `.hif`) are read as smartphones write them. The 4:2:2 `.hif` files of some cameras and
>   files that hold a burst of pictures cannot be read: export them as JPEG and import those.
> - The first picture of a GIF is used as an image.

### Other Files

- MPEG-1 / MPEG-2 video inside AVI files (written by capture cards or conversion software) is read along with the AVI
  audio and converted for the disc.
- Video stored without loss in an older format is read too: QuickTime Animation in a `.mov`, HuffYUV, UT Video (8-bit)
  and FFV1 in an `.avi`, `.mkv` or `.mov`.
- Flash Video (`.flv`) is read when its video is H.264 and its sound is AAC or MP3, as OBS and other recorders write it.
  A file with the older videos of the format (Sorenson H.263, On2 VP6, Screen Video) or with HEVC, VP9 or AV1 cannot be
  read: convert it in another application first. Of one with other sound (Nellymoser, Speex), the picture alone is used,
  and the status bar names the sound that is left out.
- SVG is drawn at the display size, so it does not blur.
- Subtitle text supports UTF-8 / UTF-16 / Shift_JIS, and the older encodings of other languages (Windows-1252, GBK and
  so on), which are recognized from the text.
- If an EffectCraft project (`.ecproj`) has multiple compositions, choose the one to use in the asset's **Composition**
  property (if none is chosen, the composition open in EffectCraft is used). Importing the same file again allows using
  different compositions for each asset.
- DTS sound goes directly onto DVD and Blu-ray audio tracks without decoding (48 kHz, up to 1509.75 kbps; of DTS-HD,
  its core): that of DTS files (`.dts`, `.dtshd`, `.dtsma`) and that in a video (MKV, MP4, MOV, MPEG program and
  transport streams). It does not play in the monitor or preview.
- A WAV can hold DTS or Dolby Digital in place of plain sound (a DTS music CD read into the computer, a recorded S/PDIF
  output), which other players play as noise. It is recognized: the DTS goes onto the disc as it is, and the Dolby
  Digital as it is or converted. A DTS music CD has 44.1 kHz, which neither a DVD nor a Blu-ray takes: the project check
  says so.
- DiscCraft cannot decode DTS, Dolby TrueHD and MLP. DTS can therefore not be the sound of a menu or a slideshow, nor be
  converted to Dolby Digital, and `.thd` and `.mlp` files cannot be imported. A timeline made from a video gets a track
  for each of its sound tracks but those in Dolby TrueHD and those in DTS that cannot go on a disc as it is, which the
  status bar names. The Dolby TrueHD of an `.m2ts` or `.ts` copied out of a Blu-ray carries the same sound in Dolby
  Digital: the timeline gets that one.
- SD ProRes whose frames leave the color matrix unsaid (as ffmpeg writes it by default) is read as BT.601, as its file
  description says.
- A file cut short (a copy or a download that stopped, a recording that stopped) opens as long as what it holds: a
  Matroska file (sound alone too), an MP4 or MOV (to the last picture it holds; a fragmented one too, even when it is
  cut inside a fragment), an AVI (up to its last whole frame), a FLAC file, and a transport or program stream (up to
  its last whole picture).

## 5.3 About Assets

### List and Conversion

- The Project panel rows show dimensions, frame rate, length, and whether conversion is needed.
- Assets that do not match standards are automatically converted during the build. Audio becomes Dolby Digital (AC-3) at
  192 kbps (448 kbps for 5.1); video bitrate is determined by capacity (default up to 9.8 Mbps). When the pictures around
  a cut between the clips of a DVD timeline are too large to be read in time with the sound, the build converts those
  pictures (a second or so around the cut) once more, a little smaller.
- MPEG-2 video already compatible with DVD is not transcoded. For HD Blu-ray, DVD-specific conversions do not run.
- The asset sheet of the Properties panel shows **Location**, **Media category** (video, audio, image and so on), **Format**, **Last modified** (the file's date), **DVD Transcode** and **DVD Transcode Status** (whether it needs converting, and whether that is done; hover over it to see why an MPEG-2 made for a DVD does), and **Blu-ray Transcode** and **Blu-ray Transcode Status**. When its sound goes onto a DVD as something other than Dolby Digital, **DVD Transcode Audio** shows that too (changed in [Transcode Settings](#transcode-settings))

> **Details**
>
> - Direct-use MPEG-2: Elementary stream (`.m2v`), program stream (`.mpg` / `.vob`) and transport stream (`.ts` and the
>   like) with combined video and audio (AC-3 audio also goes in directly), and video at 704×480, 352×480, or 352×240
>   (PAL: 576 / 288 lines).
> - The **Field Type** in video properties uses the same terms as Encore: **No Fields (Progressive Scan)**,
>   **Odd Field First**, **Even Field First**. It is read from the headers of the video itself for MPEG-2, H.264, DV,
>   ProRes and FFV1 (and HEVC, where they say), and from those of the file (MOV, MP4, MKV, MXF or AVI) for the others,
>   such as DNxHD, UT Video, HuffYUV and uncompressed video. A DNxHD `.mov` does not always say it there: such a file is taken for
>   progressive video. Where an H.264 file's own headers contradict each other about the order, its moving pictures decide.

### Editing and Replacing

- **Edit ▸ Edit Original** (Ctrl+E): Opens the asset in the application that created it (images in PhotoCraft, audio in
  SoundCraft, video in FilmCraft or EffectCraft). It reloads automatically upon saving.
- Right-click in the Project panel and choose **Replace Asset…**: Specify the location for offline assets. If you moved
  or renamed a whole folder, show it one file: it also finds the others that stood beside it in the same arrangement
  (other assets, subtitle pictures, located transcoded files, the ROM content folder, the disc label). Files still in
  their old place are left alone. **Show in Explorer** is also available.
- Files that go while the project is open (a USB stick pulled out, a network drive gone, a folder moved) turn offline by
  themselves, and back once they are there again. DiscCraft looks when its window comes to the front, and every five
  seconds while one is missing or another program has it open.
- A file saved again in another application while the project is open (a photo made brighter, a menu's PSD, a film exported
  once more) is read again when DiscCraft's window comes to the front: the menus, slides and thumbnails show the new one,
  and it goes onto the disc. Edit Original is not needed for that.
- Assets in use cannot be deleted. Removing them from items resets links to those items to unset.

### Pre-converting

Use **Transcode Now** (right-click or **File ▸ Transcode**) to complete conversion for an asset before the build.
Conversion runs in the background, allowing you to continue editing. When finished, the conversion status becomes
**Transcoded**, and the build uses that conversion.

> **Details**
>
> - Conversions are kept in `<Project Name>.cache` beside a saved project, or in the output location specified in the
>   Build panel for a project not saved yet ([14.6](14-build.md#146-about-output)). Transcode Now cannot be selected for
>   assets that do not need conversion or those with undecodable pictures.
> - **Revert to Original**: Discards completed conversions and returns status to **Untranscoded** (recreated by the next
>   build or Transcode Now).
> - **File ▸ Transcode ▸ Transcode All**: Pre-completes all conversions required for the project's build.
> - **File ▸ Render ▸ Project / Motion Menu / Slideshow**: Pre-creates images for each in the build cache. Changing the
>   project requires recreating motion menus. HD Blu-ray motion menus are created at that HD size.
> - **File ▸ Locate Transcoded File ▸ DVD… / Blu-ray…** (also available via right-click on video): Links files converted
>   by other software to the video. Select the video (MPEG-2 like `.m2v` for DVD) and then audio (`.ac3`, `.wav`, etc.;
>   cancel if none). Builds of that type use these files instead of the original assets, so the originals are not
>   needed. Use **Revert to Original** to unlink. Linked files are found again even if the project is moved.

**Window ▸ Progress** (F10) shows what is being transcoded and its progress, a list of files still to be transcoded, and
media loading in the background. Use **Stop** to halt conversion. Completed conversions remain; partial ones are
recreated next time.

> **Details**
>
> - Stopping occurs at the next picture boundary. Audio conversion stops at segment boundaries.
> - Builds can finish between other steps: during title multiplexing (next VOBU for DVD, next unit for Blu-ray), between
>   ROM content files, and before or during image writing (partial images are deleted).

### Transcode Settings

Right-click a video and choose **Transcode Settings…** to define how that video is converted. The dialog shows **DVD
Transcode** and **Blu-ray Transcode** quality presets on the left, **OK** / **Cancel** buttons and two picture creation
checkboxes on the right. You can also select these in the **DVD Transcode** / **Blu-ray Transcode** fields in the
Properties panel.

![Transcode Settings dialog](../images/en/assets/transcode-settings.png)

![Video asset properties](../images/en/assets/properties-asset.png)

> **Details**
>
> - For HD Blu-ray, you can choose the format for this video's title using **Codec**, **Dimensions**, and **Frame
>   Rate**, which may differ from the project format (e.g., 720p59.94 video on a 1080p23.976 disc). Any format can use
>   either MPEG-2 or H.264. **Fields** are determined by the format, and the quality preset list updates for that format
>   and codec.
> - **Use Project Settings**: Returns to the project's format, codec, and automatic rate. Videos that go directly into
>   the selected format show **Don't Transcode**. For SD Blu-ray, all titles use the project format, so this is grayed
>   out (format is chosen in Project Settings opened via **Transcode Defaults…** on the right).
> - **Use Maximum Render Quality**: Resizes with a sharp filter (Lanczos). When shrinking, thin lines and fine patterns
>   do not flicker and the picture stays crisp (an interlaced video whose height changes is first made into pictures at
>   its fields' moments, as under "Interlaced Video" above). When enlarging, it
>   interpolates with the same filter. On unless you
>   turn it off (unlike Encore, where it is off): HD video made into a DVD comes out much clearer, for a few percent more
>   time.
> - **Use Frame Blending**: When the disc frame rate differs from the video (e.g., 24 fps video on a 29.97 DVD), blends
>   pictures falling between two frames (with interlaced video, between two fields) based on proximity to each.
> - **Use Maximum Render Quality** starts checked and **Use Frame Blending** unchecked; changing them requires
>   recreating the conversion. They appear grayed out in
>   the Properties panel.
> - The **Blu-ray Transcode** list in the Properties panel shows all options (Blu-ray presets for both codecs, DVD
>   presets, SD items, **Automatic: <Format>** for each format/codec, and finally **Automatic**). Items not creatable in
>   the project are grayed out with a reason.

### Matching the Disc's Frame Rate to a Video

On an HD Blu-ray, right-click a video asset in the **Project** panel and choose **Same as Source Frame Rate**: the
disc's Blu-ray video takes the format at its current size whose frame rate is the video's, and the status bar says
**Blu-ray video set to ‹format›**. One **Edit ▸ Undo** takes it back.

> **Details**
>
> - Only the frame rate changes; the size (1920×1080, 1440×1080 or 1280×720) stays as chosen in the **Disc** panel.
> - At 1080 lines a 29.97 or 25 frames/s video takes 1080i59.94 or 1080i50: the Blu-ray formats at those rates are
>   interlaced, and the video's progressive frames go on the disc as two fields each.
> - A rate no format has at that size (50 or 59.94 at 1080 lines, 30) is refused: choose a format in the Disc panel.
> - The rate the video declares is used. A video whose pictures are not evenly timed (MPEG-2 with soft pulldown) is
>   refused; a variable-frame-rate file is taken at the rate it declares, so use a fixed-rate video as the reference.
> - The clips themselves are imported and transcoded as before.

### Quality Presets

Quality presets define video bitrate, rate control method, and audio settings together. The default is **Automatic**
(the build sets rates to fit titles on the disc). Videos with a selected preset use that rate; other videos share the
remainder.

| Rate Control | Description |
|---|---|
| VBR, 1 Pass | Average bitrate equals the target, fluctuating up to the maximum. **Automatic** uses it too. For MPEG-2 it first looks quickly over the whole clip, writing nothing (the first 20 % of the progress bar), so it keeps bits for hard scenes still to come: about 1.5 times as long as without that look (HD video made into a DVD about twice as long, nearly as long as 2 Pass). What it saw is kept in the transcode cache, so a conversion at only another bitrate (when an added title changes the **Automatic** rate, for example) does not look again (about 30 % faster for a DVD, about 25 % for an MPEG-2 Blu-ray). H.264 made by the processor gets such a look too (about 15 % longer). |
| VBR, 2 Pass | First analyzes the entire video, then converts allocating more bits to complex scenes. Takes twice as long. |
| CBR, 1 Pass | Constant bitrate (maximum equals target). |

DVD audio is **Dolby Digital** (stereo at 192 kbit/s, 5.1 at 448 kbit/s) or **PCM** (48 kHz / 16-bit; stereo uses
1.536 Mbit/s and 5.1 uses 4.608 Mbit/s, reducing the rate available for video in that title).

> **Details**
>
> - DVD presets (from Encore): For NTSC: **NTSC DV 23.976 High quality 4Mb VBR 2 Pass**, **7Mb VBR 2 Pass**, **8Mb CBR 1
>   Pass**, **NTSC DV 23.976 Low quality 4Mb CBR 1 Pass**, **NTSC DV High quality 4Mb VBR 2 Pass**, **7Mb VBR 2 Pass**,
>   **8Mb CBR 1 Pass**, **NTSC DV Low quality 4Mb CBR 1 Pass**, **NTSC Progressive High quality 7Mb VBR 2 Pass**. For
>   PAL: the same items excluding 23.976 variants. Followed by your presets and **Automatic**.
> - 23.976 presets apply film treatment: Video becomes progressive at 23.976 fps, displayed with 3:2 pull-down (the disc
>   plays at 29.97, reducing picture count to 4/5ths and increasing bits per picture).
> - **Automatic** does the same with a progressive video of 23.976 or 24 pictures a second, such as a movie. It moves as
>   smoothly as a movie DVD from a shop, and a player and a TV that can show 24 frames show the movie's own. With
>   another preset or with **Use Frame Blending**, the video is made 29.97 frames a second with the 3:2 pull-down in the
>   frames (each picture in three fields and two in turn), which takes more bits and cannot be shown as 24 frames. So is
>   a file whose frame rate changes on the way.
> - High / Low quality refers to the encoder's motion search effort (Encore quality levels 5 and 2). Low is faster; at
>   the same bitrate, pictures are slightly coarser.
> - Converted MPEG-2 video (DVD and 1080i HD Blu-ray) is encoded with I B B P … GOPs, of up to 18 pictures on a DVD (15
>   for PAL, 12 for film) and a little under a second on an HD Blu-ray. A new GOP (an I picture) starts where the scene
>   changes (the new scene's pictures are not made from the scene before).
> - Blu-ray presets (from Encore for the project format): **High Quality** (25 Mbit/s, max 30), **Long Form** (9 Mbit/s;
>   progressive formats use 8, max 11), **Maximum Quality** (35 Mbit/s; max is 35 for H.264 and 40 for MPEG-2). Followed
>   by **Automatic: <Format>**. MPEG-2 Long Form uses slightly less motion search effort (quality 3).
> - Videos going directly onto the disc show **Don't Transcode**. You can still select a preset for them; doing so
>   triggers re-conversion. Changing presets requires recreating completed conversions.
> - **File ▸ Transcode ▸ Edit Quality Presets…** allows saving up to 32 custom presets (usable in any project): Name,
>   video bitrate, **DVD** or **Blu-ray**, rate control, audio (DVD), quality (1–5), and for Blu-ray, also the
>   **Maximum** rate.

### Pixel Shape

Right-click in the Project panel and choose **Interpret Footage…** to set the pixel shape for a video. Use this when a
file incorrectly reports (or omits) pixel aspect ratio, causing pictures to look stretched or squashed vertically or
horizontally.

> **Details**
>
> - **Use the asset's pixel aspect ratio** (default) follows the file's report (a 4:3 or 16:9 SD AVI, Motion JPEG,
>   uncompressed or DV, gives it in its OpenDML header). **Specify pixel aspect ratio** offers: Square
>   Pixels (1.0), D1/DV NTSC (0.9091), D1/DV NTSC Widescreen 16:9 (1.2121), D1/DV PAL (1.0940), D1/DV PAL Widescreen
>   16:9 (1.4587), Anamorphic 2:1 (2.0), HD Anamorphic 1080 (1.333), DVCPRO HD (1.5).
> - Thumbnails, monitor, and conversions all follow the selected shape; completed conversions are recreated. New
>   timelines created from this video become 16:9 or 4:3 based on the selected shape.
> - Videos going directly onto the disc (MPEG-2 for DVD) are not transcoded for the shape you choose but enter declaring
>   it (using a copy in the build cache with only header bits changed). One of another shape than its timeline (a 4:3
>   video on a 16:9 timeline, for example) is transcoded like any other video, with black bars to keep its shape. So is
>   one that changes its shape, size, or frame rate within the part that plays (a broadcast recording that goes from 4:3
>   to 16:9, for example): each picture keeps its own shape. Trimmed to the part before the change, it goes onto the disc
>   directly.
> - MPEG-2 for DVD with longer GOPs than DVD-Video allows (more than 18 frames in NTSC, 15 in PAL, counted as they are
>   shown) is transcoded too; many editing programs and converters write GOPs of half a second to a second. Only the part
>   that plays counts: with the long ones trimmed off, the file goes onto the disc directly (such a trim snaps to a GOP).
>   To keep all of a file as it is, make it with shorter GOPs: 15 frames or fewer fit both. The reason
>   appears when hovering over the asset's **DVD Transcode Status** in the Properties panel, with the length and place of
>   the longest GOP, and in the project check.
> - H.264 and MPEG-2 that go onto a Blu-ray directly are not transcoded for their GOPs, but the project check tells of one
>   longer than a Blu-ray's: a second, or two in video that is never faster than 15 Mbit/s. x264 writes GOPs of up to 250
>   frames unless it is told otherwise (`--keyint 24` for 23.976 frames a second), and so do many programs that use it.
>   Chapters and jumps go to the start of a GOP, so ten seconds may pass between the places a player can go to. Select a
>   preset to transcode the file.
> - For still images, **Ignore alpha channel** is also available (draws colors as-is without using transparency; useful
>   for broken alpha channels). If nothing is selected, still images at DVD frame sizes (720×480, 720×486, 720×576) use
>   SD pixels; other sizes use Square Pixels.

### Metadata

**Window ▸ Metadata** lets you view and edit XMP metadata for the selected asset's file (or its video if it is a
timeline). Leaving an input field or pressing Enter writes that item immediately (clearing it deletes the item).

> **Details**
>
> - At the top are a search field (filters items containing text in name or value), the selected file's name, and
>   **Reload**. Below are 12 categories (Dublin Core, Basic, Rights Management, Media Management, Basic Job Ticket,
>   Paged-Text, Dynamic Media, Adobe PDF, Photoshop, and three EXIF groups). Expanding a category lists all standard
>   items for it, even if empty.
> - Items editable in Encore have input fields (lists like Creator or Subject are separated by ;. Rating is a dropdown;
>   Marked is a checkbox). Others show values only; structural items open with ▸.
> - Write destination: If a sidecar exists (`Name.xmp` or `Name.ext.xmp` next to the media), it writes there. PNG, JPEG,
>   and MP4 write inside the file (MP4 appends at the end, so video data is not moved). Others (MOV, MPEG, PSD, etc.)
>   create a new sidecar.
> - Commands are `asset.getMetadata` and `asset.setMetadata` (items use forms like `dc:title`).

### Markers, Copy, and Duplicate

- **Edit ▸ Update Markers from Source (Replace All Markers)** (Ctrl+F): Replaces chapter points in the Viewer's timeline
  with chapters embedded in that video file (MKV, MP4).
- Right-click in the Project panel or use the **Edit** menu to **Copy** / **Paste** (Ctrl+C / Ctrl+V) or **Duplicate**
  (Ctrl+D) menus (per page), timelines, slideshows, playlists, and chapter playlists. Duplicates get numbered names like
  "Name 2" and are placed in the same folder. Links to other items remain unchanged; links to itself point to the
  duplicate.
