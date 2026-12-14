# 11. Subtitles

[Contents](README.md) · Previous: [10. Building the Navigation](10-navigation.md#10-building-the-navigation) · Next: [12. Checking the Project](12-check.md#12-checking-the-project)

> **In this chapter**
>
> - Import subtitle files
> - Edit subtitles and set their colors and positions

## 11.1 Import

- Choose **Timeline ▸ Import Subtitles ▸ Text Script…** (SRT / WebVTT / text with timecodes; UTF-8 / UTF-16 / Shift_JIS;
  ASS / SSA, SCC, MCC, EBU STL, TTML / DFXP and SAMI files can be chosen too) to add one subtitle track to the selected timeline.
  In an SRT file, text after an empty line inside a subtitle, and a block whose timing line is missing, are read as the
  rest of the subtitle before them, as other players read them. Text in an older encoding of another language
  (Windows-1252, Windows-1251, GBK, Big5, EUC-KR and so on) is recognized.
- The track's language is the one at the end of the file's name (`movie.en.srt`, `movie.pt-BR.srt`,
  `movie.en.forced.srt`), else the subtitle language of the preferences ([18.3](18-preferences.md#183-timeline)), the
  disc's or the interface's. It can be chosen before the track is added.
- Formatting inside the file is left out (italics, colors, the tags of WebVTT), except for a subtitle's place: `{\an1}`
  to `{\an9}` in an SRT file (`{\an8}` puts it at the top of the picture), the alignment of ASS / SSA, and `line:`,
  `position:` and `align:` in WebVTT. It becomes the nearest place that a DiscCraft subtitle can have.
- An `.idx` (VobSub) with several languages becomes a subtitle track for each of them.
- You can import subtitles from images (JPG, GIF, PNG, TIF, BMP) using **Timeline ▸ Import Subtitles ▸ FAB Image Script…
  / Image Script…**.

  > **Details**
  >
  > - A FAB Image Script has one image per line (`File Start End Left Top Right Bottom`) and asks for the folder of the
  >   pictures.
  > - An Image Script uses `Display_Area (Left Top Right Bottom)` and `Directory <Folder>`, followed by lines of
  >   `Number Start End File`.
  > - Click the first image with **Map Colors** to choose the colors for **Background** (transparent), **Fill / Color
  >   1** (drawn with the group's fill), and **Outline / Color 2** (the group's stroke).
  > - Other colors become transparent, so images with three distinct colors and sharp edges look best.
  > - Selecting **Relative** shifts only the timecodes of all subtitles by a specified amount (use `-` at the beginning
  >   to shift earlier).
  > - Image subtitles appear in the timeline by their file names, and the text cannot be edited.
  > - Moving and trimming work the same as for other subtitles.
- Import a subtitle file as an asset, then drag it into the Timeline Viewer to create clips.
- **Subtitles in the Video** (MKV subtitle tracks, MP4 / MOV text subtitles and VobSub): When you create a timeline
  from such a video, the internal subtitles become subtitle tracks (up to 32). Those DiscCraft cannot read (the DVB
  subtitles and teletext of a TV recording, the captions of a Japanese one, WebVTT and TTML in an MP4, closed captions in
  a MOV) are left out, and the status bar names them.

  > **Details**
  >
  > - Text subtitles (SRT, ASS / SSA, MP4 / MOV text (tx3g)) are extracted as `.srt`, WebVTT as `.vtt`, Blu-ray PGS as `.sup`,
  >   and DVD subtitles (VobSub) as `.idx` and `.sub`. They are placed in the `<Project Name>.subtitles` folder next to
  >   the project (or a temporary folder if the project is not yet saved; saving moves them next to it), becoming regular
  >   subtitle assets that can be edited.
  > - ASS decorations (color specifications, shapes) are removed, leaving the text and its nearest place.
  > - The language is taken from what is written in the file.
  > - A VobSub without a palette (such as an MKV made from a VOB alone) is extracted with a default palette that
  >   shows white letters with a black edge.
  > - In a Blu-ray project, each VobSub picture becomes a PGS subtitle (its colors and transparency as they are, and
  >   changing while it is shown if they do on the DVD, as in a fade; enlarged to the Blu-ray's frame).
  > - In a DVD project, PGS pictures are turned into the DVD's four subtitle colors (transparent and three colors
  >   chosen from the whole track). White letters with a black edge become white, black and the gray between.
  > - Forced subtitles (shown even with subtitles turned off, such as translations of foreign-language lines) stay
  >   forced either way.
  > - To add them later, choose **Timeline ▸ Import Subtitles ▸ Subtitles in the Video** (a DiscCraft-only item).
  >   Choose it also after adding more clips to the timeline: the subtitles inside every clip are taken. Those of the
  >   same language and kind go on one track, and a track the timeline already has from one of the clips is extended.
  >   Subtitles that are all there are not added twice, unless you have edited them: then the video's own are added
  >   beside yours.
  > - When the video has been exported again with other subtitles, choose the same item: the new ones take the place of
  >   the old ones on their track. Those you have edited stay, and the new ones are added beside them.
- A `.sup` (Blu-ray PGS) or `.idx` + `.sub` (VobSub) file made for another frame size, such as a 1920 x 1080 disc's
  subtitles on a 720p title or a PAL disc's on an NTSC one, is scaled to the title's.
- Subtitles of one track that are shown at the same time go on the disc together: the later one is placed clear of the
  one already there (above it in the lower half of the picture, below it in the upper half). When they overlap by less
  than 0.4 seconds, the earlier one ends where the later one starts.
- Subtitles end with the video: what is past the end of the timeline's video is left off the disc.
- Subtitles follow the video clips: trimming the start of a clip, clearing, ripple deleting or moving it changes the
  subtitles of every subtitle track with it, as it does linked audio. The subtitle file itself is not changed, so trimming the
  clip back brings the subtitles back.

  > **Details**
  >
  > - A subtitle that was already on the screen at the new start of the clip is shown from the start for the time it has
  >   left; subtitles wholly inside a removed part are not shown.
  > - A file made for the trimmed video is imported after trimming: the times of a newly added file count from the start of the
  >   timeline. If it was added before the trim, delete its track and drag the file into the timeline again.
  > - An exported subtitle track has the times of the timeline. An SRT also has the places: `{\an8}` in front of a
  >   subtitle at the top.
- You can also read text scripts exported by Encore (UTF-16 LE). You can export as SRT / Text Script using **Timeline ▸
  Export Subtitles ▸ Subtitle Track**.
- You can also create subtitles from slide names and descriptions using **Create Subtitle** in **File ▸ New ▸
  Slideshow**.

## 11.2 Editing

In the subtitle track of the Timeline Viewer, drag the ends of clips to trim them. Double-click a clip to take the
playhead to its start, so that the Monitor shows it, and double-click the subtitle on the Monitor to edit the text
(Enter / Shift+Enter for a new line, Esc to confirm). The minimum trim length is 0.4 seconds (13 frames for NTSC, 11
frames for PAL).

![Subtitles on the Monitor](../images/en/timelines/monitor.png)

You can also create them using the subtitle buttons on the Monitor (**Previous Subtitle / Next Subtitle / Trim Subtitle
In Point to Here / Trim Subtitle Out Point to Here / Add Subtitle**). **Add Subtitle** places a clip of the default 2
seconds at the playhead position (it cannot be placed if there is less than 2 seconds until the next subtitle).

In the timeline, dragging a subtitle clip moves it along the track, and dragging the left or right end trims it.
Movement occurs in frame units, stopping at the beginning of adjacent clips, and clips cannot become shorter than 13
frames (clips originally shorter remain their length). The destination is shown with an outline, and Ctrl+Z undoes the
move. Turning on **Snap subtitle clips** (Preferences ▸ Timeline; default is Off) makes the moving end snap to the ends
of nearby subtitle clips, chapter points, or the playhead. When pressing on a chapter point line, the chapter moves as
before.

## 11.3 Appearance

When you select a subtitle clip, the **Subtitle Clip** sheet appears in Properties.

| Item | Description |
|---|---|
| Text / Duration / In Point / Out Point | Characters and times |
| Highlight | Groups 1–3 (color sets). Selecting **Track Settings** follows the track's group |
| Stroke | None / Thin / Medium / Thick / Extra Thick |
| Vertical Alignment | Vertical position (100 % is bottom) |
| Justify | Left / Center / Right (default is Center. Left and Right align to the title safe edges) |

Colors are determined by the **Color Set** in the Properties of the timeline (or slideshow for slide subtitles).
**Timeline ▸ Edit Timeline Color Set…** opens that of the timeline open in the viewer.

- The stroke is as wide beside the letters on a Blu-ray disc as on a DVD.
- Each of Groups 1–3 has fill, stroke, and anti-alias colors, each with its opacity (the default colors at first).
- Enabling **Create anti-alias color from fill and stroke** makes the anti-aliasing (the blending color at character
  edges) intermediate between the fill and stroke. Disabling it allows you to set it manually.
- Enter a **Name** and click **New** to save the current colors as a project Color Set. Saved sets can be selected from
  the **Color Set** list and deleted with **Remove** (timelines hold copies of the colors, so changing the set later
  does not affect them).
- You can exchange Color Sets with files (`.dccolors`) using **Export… / Import…**. Use **Reset to Default** to restore
  the original colors.

The Monitor and the preview show subtitles as the disc does: the same letters, outlines and places, and for `.sup` and
VobSub tracks the same pictures (on a DVD in its four colors). The first time a long one is shown, it appears after a
moment, once its file has been read.
A line wider than the title safe area is broken into several.
Characters that the subtitles' font does not have, such as Korean, Arabic or Thai letters and pictographs, are drawn in
a font of this computer that has them; only characters that none of its usual fonts has become boxes, and the
[Project Check](12-check.md#12-checking-the-project) names those.

A DVD title has 16 colors for all its subtitles. Text takes one black and three for each group in use; `.sup` and VobSub
tracks share the rest, and when they have more colors than that, some are shown in the nearest of the sixteen.

Subtitle text must fit within the title safe area (80 % of the frame). You can check the range with **View ▸ Show Safe
Areas** (Ctrl+6). Subtitles that do not fit are reported in [Project Check](12-check.md#12-checking-the-project).
