# 18. Preferences

[Contents](README.md) · Previous: [17. Advanced Techniques](17-advanced.md#17-advanced-techniques) · Next: [19. Keyboard Shortcuts](19-shortcuts.md#19-keyboard-shortcuts)

> **In this chapter**
>
> - Learn what you can decide on each page of the Preferences

Choose **Edit ▸ Preferences…** (Ctrl+K). Select a category in the list on the left to see its settings on the right.
Settings take effect when changed, and the window closes with **Close** (Esc, or the × at the top right). Item labels are
aligned in a right-justified column, and descriptions appear in small text below the input fields.

![Preferences (General)](../images/en/preferences/prefs-general.png)

Settings other than menus are saved to this computer's configuration (`config.toml`) and apply to all projects. Menu
settings are saved with the project.

## 18.1 General

- **Default TV Standard**: The default for new projects (NTSC / PAL).
- **Playback Quality** (High / Draft / Automatic): The image size when playing titles in the Monitor. High uses the
  disc's frame size, Draft uses half that size, and Automatic (default) halves only HD larger than 1280 × 720 (so
  1080-line titles play smoothly).
- **Autosave** (Off / every 5, 10, 15, 30 or 60 minutes; every 10 minutes at first): Keeps a copy of a project with
  unsaved changes at this interval. If DiscCraft ends unexpectedly, the next start shows **Recover Unsaved Work**:
  **Recover** opens what was in it (unsaved, saving to the original file), **Discard** deletes the copy, and closing the
  dialog asks again at the next start.
- **Check for Updates at Startup** (default off): Asks GitHub for a newer release each time DiscCraft starts. When off,
  DiscCraft asks only when you choose **Help ▸ Check for Updates…** ([23. Troubleshooting](23-troubleshooting.md#23-troubleshooting)).

## 18.2 Audio/Video Output

- **Audio Output Device**: The device that plays sound for the Monitor and Preview. Choose System default or one of the
  output devices (takes effect when playback starts next; if a selected device is missing, it falls back to the default
  device).
- **Video Output**: Displays the video from the title playing in the Monitor or Preview on another display in full
  screen, or in **A window of its own** (Off / A window of its own / Connected displays). Pressing Esc in that window
  turns it off.
- **Disable video output when in the background** (On by default): Hides the output windows while no DiscCraft window is
  in the foreground.

> **Details**
>
> - When displaying full screen on another display, DiscCraft windows remain above other windows and the taskbar of that
>   display while you work (except if the DiscCraft window is on the same display).
> - Menus are not displayed; only the title video is shown.

## 18.3 Timeline

- **Still duration**: The length of slides in new Slideshows (default 6 s).
- **Subtitle duration**: The length of subtitles added in the Monitor (default 2 s).
- **Audio Language** / **Subtitle Language**: The language for new tracks (if empty, uses the disc's audio language).
- **Snap subtitle clips** (Off by default): Dragged Subtitle Clips snap to the edges of nearby Subtitle Clips, Chapter
  points, and the Playhead.

## 18.4 Preview

Settings for the player emulated by the Project Preview and Monitor. With the defaults (Widescreen, All regions, No
language, No level), any disc plays as is.

- **TV Mode**: 16:9 Widescreen, 4:3 Letterbox (displays 16:9 titles on a 4:3 screen with top and bottom bands), or 4:3
  Pan & Scan (displays the center of a 16:9 title filling a 4:3 screen, cropping the sides).
- **Player Region Code**: All regions, or one of 1–8. DVDs restricted to other regions will not open in Preview (the
  reason appears in the status bar).
- **Audio Language** / **Subtitle Language**: When the disc does not select a track, chooses the first audio/subtitle in
  this language for the title (this also applies to built Blu-rays opened in Preview).
- **Player Parental Level**: None, or one of 1–8. Discs with a Parental level (Build panel) higher than this will not
  play, just like on a locked player.
- **Preview Playback Quality**: The same selection as **Playback Quality** in General for titles in the Project Preview
  (default is High).

![Preferences (Preview)](../images/en/preferences/prefs-preview.png)

## 18.5 Media

Locations for **Library Content** (items in your Library) and the **Media Cache Database** (remembered lengths,
dimensions, and thumbnails for media files, plus indexes for large files). Each has **Browse…** (place in another
folder), **Default** (reset to next to settings), and **Show in Explorer**. **Clean** empties the media cache.

> **Details**
>
> - Only MKV and transport streams (`.m2ts` / `.ts` / `.mpg` / `.vob`) have indexes. Large files open immediately on the
>   next launch.
> - Selecting a folder containing a Library opens that Library; any other folder gets a copy of your
>   items, with their files and your own styles.
> - The cache uses the new folder from the moment it is selected, leaving the previous folder intact.
> - After **Clean**, files are re-read when needed next (build conversions, in `<Project Name>.cache` beside a saved
>   project or in the build output for a project not saved yet, are not deleted).
> - Nothing is written inside or next to asset files.

![Preferences (Media)](../images/en/preferences/prefs-media.png)

## 18.6 Menus

Defaults for the button routes and the button name synchronization of new menus.

- **Route Buttons Up / Down**: how the up and down arrow keys move. **Wrap Up / Down** wraps at the end of a column
  (**Wrap within Same Column** or **Wrap to Next Column**)
- **Route Buttons Left / Right**: how the left and right arrow keys move. **Wrap Left / Right** wraps at the end of a
  row (**Wrap within Same Row** or **Wrap to Next Row**)
- **Exclude Next and Previous Buttons**: automatic routes leave the Next and Previous buttons out of the rows and
  columns, reached from the buttons at the ends
- **Button Sync Defaults**: whether new buttons start with **Sync Button Text and Name** (changing the button's text
  renames it) and **Set Name from Link** (linking a button names it after the target) on

These are **saved with the project** (routing remains the same regardless of
which computer builds it).

## 18.7 Memory

- **Installed RAM**
- **Transcodes at a time**: Automatic (number of processor cores) or a specific number. Builds and "Transcode Now"
  convert multiple titles simultaneously, using memory for each conversion; reduce the number if you want to leave
  memory for other applications. Of videos in H.264, HEVC, VP8, VP9 and AV1, no more than eight are converted at a time,
  as more take longer. H.264 that the processor makes for a Blu-ray in one pass is converted in stretches when
  the clip is 20 seconds or longer: as many at a time as this number, up to eight (about 0.7 GB of memory each for 1080p),
  and in no more than half of the installed memory.
- **Use the hardware encoder for HD H.264** (Windows. Selectable only when a graphics card encoder is found. Off by
  default): Encodes Blu-ray 1080p and 720p H.264 using hardware instead of the processor. Interlaced H.264 (1080i, and
  an SD Blu-ray's 480i and 576i) is encoded by hardware only on an NVIDIA graphics card that can encode fields (the
  Blackwell generation, such as the RTX 50 series). On an NVIDIA graphics card, progressive H.264 and HEVC video (10-bit too) in an MP4 / MOV / MKV file or a transport
  stream (`.m2ts` / `.ts` / `.mts`)
  (4K or 1440p sources, for example; HDR in HLG or PQ and BT.2020 too, its colors converted as the processor
  converts them), is decoded and encoded inside the card, without pictures coming back to
  the processor, also at another frame rate than the disc's (each frame shows the picture of its time), with black
  bars beside or above and below a picture of another shape, turned upright as its file says (as a phone's often
  is), and as fields on a 1080i disc. An interlaced source goes inside the card too: when the disc is interlaced at
  its height and frame rate (1080i), its fields stay apart, scaled across only; on a disc of another height or rate, or
  a progressive one (720p or 1080p), each field is made a whole picture on the card, exactly as the processor makes
  it. A picture of another size than the disc's is scaled on the card with the processor's filter, that of **Use
  Maximum Render Quality** (even when that is off for the clip). 4K 10-bit HEVC to 1080p goes from 20 frames a second
  to about 300, 1080i (H.264 at 24 Mbit/s) to 720p from about 100 to about 600. Other video (MPEG-2, for example) goes
  the usual way.
- **Hardware encoding** (**Best Quality** / **Balanced** / **Fastest**. Balanced by default. Selectable only when the
  hardware encoder is used): How the hardware encoder weighs speed against picture quality. Measured on NVIDIA's
  encoder with a Blu-ray's 1080p (15 Mbit/s), Best Quality made 205 frames a second, Balanced 292 and Fastest 318,
  with no measurable difference in the pictures (within 0.02 dB). Other makers' encoders weigh it their own way. It
  does not apply to 1080i (NVIDIA's field encoding).
- **Use the graphics card to scale and convert pictures** (Off by default): Pictures that cannot be passed to the
  encoder as they are (RGB sources, stills, a DVD's pictures) are scaled and converted to 4:2:0 on the graphics card,
  filtered much as Use Maximum Render Quality does (a little different from the default bilinear scaling used when it
  is off). Faster mainly when small pictures are enlarged for a Blu-ray. Without a graphics card that opens, the
  processor does it.

> **Details**
>
> - 1-pass (VBR or CBR) works as is. 2-pass creates a 1-pass first, then adjusts the average and re-encodes only if the
>   size deviates from the target by more than 2% (4–6 times faster than processor 2-pass, with equal or better
>   quality).
> - Video matching the disc's dimensions and color space passes decoded frames directly to the encoder.
> - 1080i H.264 (1440 × 1080 too) is encoded by the NVIDIA encoder, each frame as its two fields (about 2.6 times as
>   fast as the processor, with the same quality). On cards that cannot encode fields, the processor converts it.
> - MPEG-2 (a DVD's video, for example) and videos that the encoder fails on are converted by the processor.
> - On the command line, environment variables choose the same: `DISCCRAFT_HARDWARE_ENCODER=1` (use the hardware
>   encoder), `DISCCRAFT_HARDWARE_SPEED=quality` / `balanced` / `speed` (Best Quality / Balanced / Fastest) and
>   `DISCCRAFT_GPU_CONVERSION=1` (use the graphics card to scale and convert pictures).

## 18.8 Interface

- **Language**: English / 日本語. On macOS it can also be switched in the app menu's **Language**. Until you choose manually, it follows the
  OS display language on each launch (Japanese for Japanese OS, English otherwise).
- **Appearance**: **System** (follows the OS's dark or light), **Dark** (default) or **Light**.
- **Dark Theme** / **Light Theme**: the theme for each appearance: **DiscCraft (Encore)** (default; DiscCraft's colors,
  after Encore's), the built-in themes the other Craft apps have, or a theme in the Craft theme library.
- They switch at once and persist to the next launch. The appearance and the themes are shared with the other Craft
  apps (PhotoCraft and the rest): changing them in one changes them in the others (DiscCraft (Encore) is DiscCraft's
  own; the other apps show their default instead).

![Preferences (Interface)](../images/en/preferences/prefs-interface.png)
