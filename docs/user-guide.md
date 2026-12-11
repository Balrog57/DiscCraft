# DiscCraft User Manual

English | [日本語](user-guide.ja.md)

> The manual in chapters, with pictures of the screen, is in [manual/](manual/en/README.md). It is newer than this
> page.

How to use DiscCraft, in the order the work goes. Names of commands and
panels are the ones the English interface shows. Chapters 1 to 13 are the reference for every screen;
[chapter 14](#14-advanced-techniques) is the recipes: scene-selection menus, hidden buttons, routing by
hand, motion menus, bit budgeting.

## Contents

1. [About DiscCraft](#1-about-disccraft)
2. [Getting started](#2-getting-started)
3. [The screen](#3-the-screen)
4. [Importing media](#4-importing-media)
5. [Making a timeline](#5-making-a-timeline)
6. [Making a slideshow](#6-making-a-slideshow)
7. [Playlists and chapter playlists](#7-playlists-and-chapter-playlists)
8. [Making menus](#8-making-menus)
9. [Building the navigation](#9-building-the-navigation)
10. [Subtitles](#10-subtitles)
11. [Checking the project](#11-checking-the-project)
12. [Previewing](#12-previewing)
13. [Building](#13-building)
14. [Advanced techniques](#14-advanced-techniques)
15. [Preferences](#15-preferences)
16. [Keyboard shortcuts](#16-keyboard-shortcuts)
17. [Command line and scripts](#17-command-line-and-scripts)
18. [Using it from an AI agent (MCP)](#18-using-it-from-an-ai-agent-mcp)
19. [Limits and rules](#19-limits-and-rules)
20. [When something does not work](#20-when-something-does-not-work)

## 1. About DiscCraft

DiscCraft is authoring software that makes DVD-Video and Blu-ray (BDMV) discs from video, audio and still images.
You put together menus, chapters, several audio and subtitle tracks and the navigation; media that does not fit
the format is converted automatically; the result is written to a folder or an ISO image.

What it does:

- DVD-Video (`VIDEO_TS` folder, ISO) and Blu-ray (`BDMV` folder, ISO)
- Still menus and motion menus, buttons and highlights, menus made from PSD files
- One title made of several video clips, chapters, audio and subtitle tracks
- MPEG-2 video that already fits a DVD, and AC-3 / WAV / DTS audio, go on the disc as they are, without conversion
- Slideshows, playlists, chapter playlists, First Play, the Title button
- A preview without building (Project Preview), and playback of the built disc in the Monitor
- The same operations from the GUI, the command line and MCP (every operation is an engine command)

What it does not do (for now):

- Burning discs on macOS and Linux. On Windows the Build panel's **Disc** output writes to a recorder's disc; elsewhere
  DiscCraft makes folders and ISO images and burning is left to other software
- Copy protection (CSS, AACS and the like). Only the region code flags
- BD-J menus (Blu-ray is HDMV only), encoding DTS / Dolby TrueHD / DTS-HD (a DTS file can go on a disc as it is)
- Editing video itself (edit in FilmCraft, make the disc in DiscCraft)
- 4K (Ultra HD Blu-ray)

Blu-ray video is SD (720×480 / 720×576) or HD. HD is H.264 for 1080p (23.976 / 24) and 720p, and
MPEG-2 for 1080i (59.94 / 50), or H.264 with **H.264 (every format)** as the disc's **Blu-ray codec** (coded as interlaced
frames, the top field first, at H.264's bitrates). SD is MPEG-2, as on a DVD, or with **H.264 (every format)** H.264
of 720×480 / 720×576 coded as interlaced frames, its pixels shaped for the title's 4:3 or 16:9 (budgeted as HD
H.264 is; the menus stay MPEG-2). With **MPEG-2 (every format)** 1080p and 720p are MPEG-2 too, as
progressive pictures at the format's frame rate (MPEG-2's bitrates). A video can also have a codec of its own
(**Transcode Settings…**, see 4.1). Each 1080 format is also offered 1440×1080 wide (1440x1080 59.94i / 50i / 23.976p
/ 24p: HDV's and AVCHD's size, its pixels 4:3 wide so it is shown 16:9); its video is made 1440 wide, and the menus and
subtitles stay 1920×1080 as the Blu-ray specification draws them. Sources shot at 29.97 or 25 fps become HD at their own speed with 1080i 59.94 / 50
(the Blu-ray specification has no 1920×1080 at 29.97p / 25p, so each frame goes on the disc as the two fields of 1080i).
HD video averages 12 Mbps as H.264 and 25 Mbps as 1080i MPEG-2. When the titles are too long to fit the disc at that rate,
it is lowered automatically until they fit (down to 3 Mbps for H.264 and 8 Mbps for MPEG-2; past that the disc cannot be built).
The capacity meter and Check Project estimate with the same bitrate.
H.264 in an `.m2ts` / `.mkv` / `.mp4` / `.mov` that a Blu-ray can carry, at exactly the disc's frame rate, goes on the disc as it is,
without conversion (see 4.1).

## 2. Getting started

### 2.1 The Welcome screen

The Welcome screen opens at startup.

- **Recent Projects**: files you have opened (up to 10). Click a row to open it.
  **Remove from List** in the right-click menu takes it off the list (the file stays). A file that is gone is gray
  and cannot be opened
- **New Project**: opens the New Project dialog
- **Open Project…**: choose a `.dcproj`
- **Exit**: quits the application

After the Welcome screen is closed, **File ▸ New ▸ Project** (Ctrl+N) and
**File ▸ Open Project…** (Ctrl+O) do the same.

### 2.2 New project

The **New Project** dialog has two tabs, **Basic** and **Advanced**.

| Tab | Fields |
|---|---|
| Basic | Name, location, authoring mode (DVD / Blu-ray), television standard (NTSC / PAL), Blu-ray video format (Blu-ray only), a summary of the transcode settings |
| Advanced | Aspect ratio (4:3 / 16:9), disc size (DVD5 / DVD9, BD25 / BD50 / BD100 / BD128) |

- With an empty location, you are asked for one when you save
- A relative location such as "discs" (one that does not start with a drive or /) is a folder inside your Documents folder
- The default television standard can be changed in [Preferences](#15-preferences)
- A new Blu-ray project is HD: 1920 x 1080 at 23.976 fps with NTSC, 1080i at 25 fps in H.264 with PAL (both as in
  Encore's New Project dialog). Files that fit the
  format go on the disc as they are; the others are converted, by default at 12 Mbps on average with H.264 and
  25 Mbps with MPEG-2 (1080i); when the disc has room the rate goes up to use it (as far as 25 Mbps for H.264 and
  32 Mbps for MPEG-2), and when it is short it comes down. With **SD (MPEG-2)** as the Blu-ray video format, HD sources are converted down to SD
- **OK** creates `<location>/<name>.dcproj` at once and editing starts

What you can change later: authoring mode, Blu-ray video format, aspect ratio and size in **File ▸ Project Settings…**; the disc's name
and size under **Disc Info** in the **Build** panel; all the disc's settings in the **Disc** panel
(the Blu-ray video size, SD (MPEG-2) / HD (H.264), is there too, and the Blu-ray codec: **Automatic (MPEG-2 for SD and
1080i)**, **H.264 (every format)** or **MPEG-2 (every format)**).

### 2.3 Saving

- **File ▸ Save** (Ctrl+S). Building saves first as well
- **File ▸ Save As…** (Shift+Ctrl+S)
- Closing a project, opening another or quitting with unsaved changes asks first
- Closing, opening or creating a project while a build, Transcode Now or Render runs asks whether to stop it
  (**Stop** stops it and goes on once it has ended; **Cancel** leaves it running)

A project (`.dcproj`) is a JSON text file. Media is not copied; it is referred to by path.
Media that is moved elsewhere becomes "offline"; tell DiscCraft the new place with **Replace Asset…**.
A `<project>.menus` folder may appear beside the project (it holds the PSD files of menus edited in PhotoCraft
or another application).

### 2.4 Where settings are kept

The workspace layout, the display language, the recent projects and the column widths are kept in a settings file.

| Place | Contents |
|---|---|
| Windows: `%APPDATA%\disccraft\config.toml`<br>Others: `~/.config/disccraft/config.toml` | Workspaces, panel layout, display language, recent projects, default television standard |
| `library.json` in the same folder | Your own menus, buttons, backgrounds, text items, layer sets and replacement layers added to the Library |

## 3. The screen

The toolbar is under the menu bar, the status bar is at the bottom, and panels (docking tab groups) fill the rest.
The status bar shows the result of the last operation and the progress of a build (a part of DiscCraft that Encore
does not have).

### 3.1 Menu bar

Eight menus: **File / Edit / Object / Menu / Timeline / View / Window / Help**.
Items and shortcuts follow Encore's defaults. The ones used most:

- **File ▸ New ▸** (Project / Menu / Timeline / Slideshow / Playlist / Chapter Playlist)
- **File ▸ Import ▸** (Asset… / Menu… / Pop-up Menu… / Menu Page… / Timeline… / Slideshow…)
- **File ▸ Preview / Check Project… / Build ▸ Folder… · Image…**
- **Edit ▸ Preferences…**, **Edit ▸ History ▸** (step back through the list of operations that can be undone)
- **Object ▸** (Convert to Button / Convert to Replacement Layer / Convert to Object, Create Subpicture, Specify Link…, Drop Shadow…, Flip, Rotate, Arrange, Align, Distribute)
- **Menu ▸** (New Menu, Create Chapter Index, Replace Menu…, Add New Page, Edit Menu Color Set…,
  Set Menu User Operations…, Save Menu as File…, Save Menu as Template…, Set End Action…)
- **Timeline ▸** (New Timeline / New Slideshow / New Chapter Playlist, adding and removing tracks,
  importing and exporting subtitles, adding chapter points)
- **View ▸** (zoom, the three subpicture states, safe area, button routing, guides, chapter names)
- **Window ▸** (workspaces, showing and hiding panels, display language)
- **Help ▸** (Join the ArtCraft Discord… / ArtCraft Website / DiscCraft on GitHub / Report an Issue… /
  Reveal Log Files… / System Compatibility Report… / Check for Updates… / About DiscCraft / DiscCraft Help… (F1)).
  Resting the pointer on an item shows the address it opens or what it does. **DiscCraft Help…** opens this manual

### 3.2 Toolbar

Menu editing tools on the left, the workspace choice at the right end.

| Tool | Key |
|---|---|
| Selection tool | V |
| Direct Select tool | A |
| Move tool | M |
| Rotate tool | R |
| Text tool | T |
| Vertical Text tool | Y |
| Zoom tool | Z |

To their right are the **Edit Menu in PhotoCraft** (Shift+Ctrl+M) and **Preview** (Alt+Ctrl+Space) buttons. As in
Encore, the chosen tool looks pressed in, and the tool under the pointer is framed with its icon in gold.

### 3.3 Panels

The default workspace is laid out as in Encore.

| Place | Tabs |
|---|---|
| Left | Project / Menus / Timelines / Build |
| Center | Monitor / Menu Viewer / Flowchart |
| Upper right | Properties / Disc / Character / Metadata / Progress |
| Lower right | Library / Layers |
| Bottom | Timeline Viewer / Slideshow Viewer |

- **Project**: the list of every item (assets, timelines, menus, slideshows, playlists, chapter playlists,
  folders). Columns can be sorted, shown or hidden and resized. The right-click menu has Open / Rename… /
  Set as First Play / Replace Asset… / Show in Explorer / Delete and more
- **Menus**: the list of menus and the buttons of the selected menu. A menu's right-click menu is Encore's: Set as
  First Play / Copy / Clear / Rename… / Edit Menu in PhotoCraft / Open / Preview from Here; a button's is Clear /
  Open in Menu Viewer / Open Link / Preview from Here (the menu with that button selected)
- **Timelines**: the list of timelines and, below it, the chapters of the selected timeline (number, name, timeline,
  chapter in, poster frame). A click selects a chapter, a double click opens it in the Timeline viewer. A timeline's
  right-click menu is Set as First Play / Copy / Clear / Rename… / Open / Preview from Here; a chapter's is Clear /
  Open / Preview from Here (the title from that chapter). The first chapter cannot be cleared
- **Build**: the [Build panel](#13-building)
- **Monitor**: playback of the built disc, and the preview of a timeline. The control bar below lays its buttons out
  as Encore does: the zoom and safe area button on the left; in the middle the five subtitle buttons |
  one frame back / play and stop / one frame forward | previous chapter / the current chapter's number / next
  chapter / Add Chapter Point; on the right the playback speed (0.5× to 8×; J slower, L faster, K stop: handy for
  finding where to put chapter points. The sound keeps its pitch up to 2×; faster playback is silent),
  **Open Build Output** and the current time in orange at the right end. When the Monitor is narrow, the speed menu, Open Build Output and
  the subtitle buttons are hidden in that order. Below the bar, a scrub bar with chapter flags. Home and End take the
  playhead to the start and end; the poster frame is set from the Timeline menu
- **Menu Viewer**: the menu's canvas. The tab is named after the open menu. The tab's ▼ lists **Close** (closes this
  menu in the viewer and shows the one opened before it), **Close All** (empties the viewer) and the menus opened in
  this viewer (choose one to switch to it; the other viewers' tabs work the same way). Its bar, as Encore's, is a row of
  picture buttons (hold the pointer over one for its name): the zoom, **Correct menu pixels to the TV screen**,
  **Show / hide safe areas**, **Set button routing**, **Show guides**, **New guide**, the **Normal** / **Selected** /
  **Activated** subpicture, and the previous and next page with the page's mark between them (its tip gives the
  page number). A button that is on is pressed in; at first, as in Encore, only the first one is. The subpicture
  buttons go one at a time: the one pressed shows that state's subpicture on every button of the menu, and pressing
  it again shows none. Buttons are added with **Menu ▸ Add Button**
- **Flowchart**: a diagram of the items and their links. Nodes can be dragged
- **Properties**: the sheet of the selected item. With nothing selected, the disc's settings. A field such as a name or
  a button's text is applied with Enter, Tab or a click elsewhere (selecting another item at once still gives the text
  to the one you were typing for)
- **Disc**: the disc's name, description, aspect ratio, audio / subtitle, user operations
- **Layers**: the menu's layers (eye and lock, `(+)` button sets, `(=1)`–`(=3)` highlights, T for text, % for shapes;
  the background is fixed)
- **Library**: DiscCraft's own presets (menus / buttons / images / backgrounds / layer sets / shapes / replacement
  layers) and your own items (also text items). Under the preview, a picture button for each kind, as in Encore: a
  click shows that kind only (a click on the only kind shown brings them all back), and Ctrl+click adds or removes
  that kind. The list is framed, with the kind's picture before each name (hold the pointer over a row for the kind's
  name). Under it on the right, picture buttons: **Place**, **Replace**, **Set Background**, **New Menu**, **Add
  Item** and **Delete Item** (their tips name them; the ones that do not apply to the selected item are dim)
- **Timeline Viewer**: a timeline in the same form as FilmCraft's (waveform), with Encore's ruler and track
  headers. At its top left, **Timeline:** and **Source:** with their times in orange (the source time is where the
  playhead is in the clip's file). A clip shows its file's name with the extension (00001.m2ts) and, as in Encore,
  under it the picture at its head and at each chapter point, each until the next (a clip that fades in from black
  shows its first lit picture). The pictures are made in the background, wait while the Monitor plays (so that
  playback stays smooth) and are remembered, so the project shows them at once the next time it is opened. The
  chapter points are numbered flags (1 the first) in the band under the ruler's ticks. A header
  shows the video's eye, an audio track's speaker (the track heard in the monitor) or a subtitle track's eye (the
  track shown in the monitor), then the name, and at its right **◂ ▸** (**Previous Clip** / **Next Clip**): the
  playhead goes to the start of the clip before / after it on that track and chooses that clip; past the last
  clip, **▸** goes to its end. An arrow with nowhere to go (◂ at the head of the timeline) is dim, as in Encore.
  The header rows are a lighter gray than the timeline. The orange times (here and in the Monitor) are Encore's hot
  text: drag one sideways to move the playhead a frame a point, or click it and type a timecode (Enter goes there,
  Esc leaves it)
- **Slideshow Viewer**: the list of slides and their order, scaling and transitions

### 3.4 Rearranging panels and workspaces

Tabs can be dragged to reorder them, move them to another group, split a group or float them. A middle click or ×
closes one; opening it again from the **Window** menu puts it back where it was. The layout is saved automatically
for each workspace.

The **≡** at the right end of each group's tab strip opens the panel menu (as in Encore): **Undock Panel**,
**Undock Frame** (the whole group), **Close Panel**, **Close Frame** and **Maximize Frame** (the group fills the
window; choose it again, now **Restore Frame Size**, to bring the other groups back). The Flowchart and the Library
add their own items below.

**Window ▸ Workspace** lists four built-in workspaces and the ones you saved.

| Name | What comes to the front |
|---|---|
| Default | Encore's default layout (all groups) |
| Menu | The list of menus, the Menu Viewer, Layers |
| Navigation | The Flowchart |
| Build | The Build panel and Disc |

**New Workspace…** saves the current layout under a name (up to 32, names up to 64 characters).
**Delete Workspace** and **Reset “name”** are here too. The **Workspace** combo at the right end of the toolbar
switches as well.

## 4. Importing media

### 4.1 How to import

- **File ▸ Import ▸ Asset…** (Ctrl+I)
- While a PSD or PhotoCraft file is read for importing or placing, the status bar says "Reading ‹name›…"; the
  window keeps going, and the import (or placing) happens once the read is done
- Drag and drop files onto the window (a dropped folder gives the media files inside it; up to 500 at a time)
- **File ▸ Import ▸ Timeline…** (Shift+Ctrl+T): makes an asset and a timeline for each chosen video
- **File ▸ Import ▸ Slideshow…** (Shift+Ctrl+G): makes one slideshow with the chosen images as its slides
- **File ▸ Import ▸ Blu-ray…**: makes a timeline of a playlist of a Blu-ray, to make a DVD of it or a disc with new
  menus. Choose the disc's drive, its folder (the one holding `BDMV`), or the drive of a disc image mounted in
  Explorer; the dialog lists its playlists (length, chapters, clips, sound) with the main one, the longest, chosen.
  The playlist's clips are laid out in order, trimmed as it plays them, with its chapter points and an audio track
  for each sound stream DiscCraft reads (LPCM, AC-3) in the disc's language. DTS sound (of DTS-HD, its core) is
  taken out of the disc with the subtitles as a `.dts` and becomes an audio track that goes on the disc as it is (it
  does not play in the monitor). Dolby TrueHD sound is taken out the same way as a `.ac3` of the Dolby Digital (AC-3)
  it carries beside its own, and becomes an ordinary Dolby Digital audio track (a TrueHD stream without Dolby Digital
  in it is named as left out, with that reason); DTS-HD LBR streams are named as left out in the status bar. Its subtitles (PG) come in too, as subtitle tracks in the disc's languages:
  they are taken out of the disc after the timeline is made, while you go on working (the status bar shows how far;
  the first time, reading a disc in a drive through takes some minutes). In a DVD project the build turns them into
  DVD subtitles (four-color pictures). Encrypted discs cannot be read, nor the HEVC playlists of an Ultra HD Blu-ray
  (the list says so). The timeline shows at once; the clips are opened in the
  background, so their pictures may take a minute to appear.
  With **Make the disc's menu a menu too** (on at first), the first menu the disc shows becomes a motion menu of
  the project: its picture is the first 30 seconds of the disc's menu video, with its music, and each of its
  buttons that plays something becomes a button at the same place, highlighted by the shape of the disc's
  highlight (half see-through, so the words under it stay readable), linked to the chapter of a timeline of what
  it plays (a timeline already imported from the same playlist is used, others are imported). Buttons that only
  change the disc's own settings (subtitles, commentary, pages) are left out. The disc then starts with the menu
  and the titles go back to it. It is a draft: arrange the buttons further by hand, or with an AI agent (MCP).
  An SD disc whose MPEG-2 goes on the DVD as it is can have chapters that do not start at a closed GOP; the
  project check reports them (transcode that video)
- **File ▸ Import ▸ Menu… / Pop-up Menu… / Menu Page…** (Shift+Ctrl+I / Shift+Ctrl+K /
  Shift+Ctrl+U): makes a menu from a layered PSD (or a PhotoCraft `.pcraft`). As in Encore, the Project panel shows
  the menu only: the PSD is part of the menu (it is not listed among the assets and goes when the menu is deleted).
  A project made with an earlier version, which listed such PSDs, is put right when it is opened

A large video hours long (an mkv or mp4 of tens of gigabytes) is opened in the background right after it is imported.
The window does not stop meanwhile; the status bar says "Reading media…", and when the file is open its length, size and
thumbnail and the disc's usage come in. A file's length, size and thumbnail are remembered once it has been opened, so
the next time the project is opened there is no wait (while the file's place, size and modification time stay the same).
The length, size and frame rate of an mkv (H.264) are read from the front of the file, so they and the disc's usage are
there at once; only its thumbnail waits for the file to be opened.
The frames shown in the Monitor and in menus, and the pictures of a timeline's clips, also stay empty until the file is
open, and the window does not stop.
The Monitor's picture is decoded in the background, so while the playhead is dragged it shows each frame that is ready
in time.

Interlaced H.264 (1080i or 576i / 480i from a camcorder or a recorder, coded as field pictures or as MBAFF frames) is
decoded: its thumbnail and Monitor picture show, a DVD converts it, and so does a Blu-ray of another format. A 1080i
Blu-ray still carries it as it is, without conversion ("H.264 that goes on an HD Blu-ray as it is" below).
An interlaced video at the DVD's own frame rate (1080i 59.94 or 480i for NTSC, 1080i 50 or 576i for PAL; MPEG-2 or
H.264) keeps its two fields apart on a DVD: each field is scaled on its own and the pictures are marked interlaced, in
the source's field order, so motion stays as smooth as in the source instead of two moments blending in every line
(with "Use Maximum Render Quality", when the height changes, each field's moment is first made a whole picture with
the frames before and after it, then scaled with the filter and woven back into fields: still parts take the lines of
both fields, so fine detail stays). Where the picture moves,
the two fields are also predicted each on its own, so it looks better at the same bit rate. Converted to Blu-ray's
interlaced formats (1080i 59.94 / 50 and SD), such video keeps its two fields apart the same way (predicted as fields
too with MPEG-2); video with the bottom field first stays bottom field first. Film (23.976) and video of another frame rate are scaled as whole frames as
before. Interlaced video made into a format that does not keep fields apart (a progressive Blu-ray, a film DVD,
another frame rate) keeps the field of each moment; the other field's lines stay where the frames before and after
show no motion and are filled in from the kept field where something moves, so no comb-like stripes of two moments
appear (720p 59.94 gets each field's motion).
A video whose picture cannot be decoded (for example MPEG-4 Part 2, DivX / Xvid) imports, but on a disc that has to
convert it, Check Project reports the error "The picture cannot be decoded, so the video cannot be converted for this
disc." (so you know before a build starts).
A video whose picture cannot be decoded still plays its sound on the timeline. The Monitor shows a black screen with the
reason, and the time and the playhead move on, so chapter points can be placed by ear.
Interlaced H.264 in a transport stream (`.m2ts` / `.mts` / `.ts`: AVCHD camcorders, recorders) imports too. Its length,
size and frame rate are read from the file's time stamps and header, and its Dolby Digital sound goes on the disc as it is.
Its sound (Dolby Digital, LPCM, AAC or MPEG audio) is taken out of the file the first time it is needed and kept in the
media cache, so the Monitor plays it, the waveform shows it, and a build converts sound other than Dolby Digital. Its
pictures show and convert as above, chapter thumbnails included.

**H.264 that goes on an HD Blu-ray as it is**: H.264 in an `.m2ts` / `.ts` / `.mkv` / `.mp4` / `.m4v` / `.mov` goes on the disc without re-encoding
(the picture quality is kept, and the build is fast) when all of these hold.

- Its size, frame rate and scan are those of Blu-ray Video in the disc's properties (interlaced 1920×1080 at
  29.97 / 25 fps for 1080i 59.94 / 50; progressive for 1080p 23.976 / 24 and 720p). The 1080-line formats also take
  the 1440×1080 of camcorders (HDV / AVCHD). The frame rate must be exactly the same (24 fps does not match 23.976,
  30 fps not 29.97, 60 fps not 59.94: it would play 0.1 % fast, so it is converted)
- High or Main profile, up to level 4.1, 4:2:0 at 8 bits, and no more than 40 Mbps averaged over the whole file
- In the disc's colors (the 16–235 range, and BT.709 for HD; full-range video, or HD marked as BT.601, is converted)
- It starts with a key frame (IDR)
- For 1080i, it is the timeline's only clip

A clip of such a file can be trimmed and still go on the disc as it is: its in point snaps to the nearest IDR
picture and its out point to the nearest key picture (or the end of the file), and the file's own sound is cut to
the same part. When the key pictures have leading B pictures (open GOPs), the clip ends a few frames early.

**HD MPEG-2 that goes on an HD Blu-ray as it is**: the MPEG-2 video of a transport stream (`.m2ts` / `.mts` / `.m2t` /
`.ts`) or a program stream (`.mpg` / `.vob`) (an HDV camcorder's 1440×1080i, a broadcast recording's 1920×1080i or 1440×1080i, 1280×720p) goes on the disc
without re-encoding too, when its size, frame rate and scan are those of the disc's Blu-ray Video, it is Main profile
at High or High-1440 level, and no faster than 40 Mbps (coded as frame pictures, or as two field pictures a frame as
some broadcast recordings are). It is trimmed at its GOPs (the
timeline's trim snaps to them), and on a 1080i disc a 1920 x 1080 one goes on as it is beside the title's other clips
too. 1440 x 1080 ones, from HDV, go on as they are when they are more of the title's clips that go on as they are
than 1920 x 1080 ones: the title is then made at 1440 x 1080 (shown 16:9), its other clips and gaps encoded at that
size (a 4:3 clip pillarboxed) and the 1920 x 1080 ones too; otherwise the HDV clips are encoded at 1920. A recording
that starts in the middle of a GOP
loses the two or so B pictures in front of its first I picture. An MPEG-2 elementary stream (`.m2v`) that fits goes
on as it is in the same way, read from the file itself (only a small index is kept in the cache).

Such a file shows "Don't Transcode" as its transcode status in the Project panel, and the size estimate counts the file's size.
The sound is handled as before (anything but AC-3 and WAV is converted to Dolby Digital). Other files are converted;
holding the pointer over the asset's **Blu-ray Transcode Status** in the Properties panel says why (for example
"H.264 level 5.1: a Blu-ray takes up to 4.1", "Not H.264" for HEVC, another size, frame rate or scan, or more than
40 Mbps on average).

### 4.2 Files that can be read

A file's type comes from its first bytes: a file with a wrong extension or none (an MP4 named `.dat`, say) is
imported as what it is when its format is one DiscCraft reads (the video, audio and image formats below). When the
contents do not tell (subtitles, Craft documents, raw AC-3 or DTS streams, a file that is not found), the extension
decides.

| Kind | Extensions |
|---|---|
| Video | mp4, mov, m4v, avi, mkv, webm, mxf, m2v, m1v, mpg, mpeg, vob, m2ts, mts, m2t, ts, dv, dif, ogv, 3gp, 3g2 |
| Audio | wav, ac3, eac3, ec3, dts, mp3, aac, m4a, mka, mp2, ogg, oga, opus, flac, aif, aiff |
| Images | png, jpg, jpeg, bmp, tif, tiff, psd, psb, pcraft, svg |
| Subtitles | srt, vtt, txt, ass, ssa, scc, mcc, stl, ttml, dfxp, smi, sami, idx (VobSub), sup (PGS) |
| Menu designs | psd, pcraft |
| Craft documents | `.scraft` (a SoundCraft session → audio), `.ecproj` (an EffectCraft project → video), `.fcproj` (a FilmCraft sequence → a timeline) |

A long sound file is not read into memory when it is opened: the part being played is decoded a little at a time.
An MPEG-2 `.m2v` is also read from the file a picture at a
time.

A WAV goes on the disc as it is (LPCM) when it is 16-bit 48 kHz; any other (44.1 kHz and so on) is converted (sound
not at 48 kHz is brought to 48 kHz by a conversion that keeps the treble; converted sound of five to eight channels stays
5.1, Dolby Digital at 448 kbps, and other converted sound becomes stereo). On a DVD
a 24-bit or 96 kHz WAV is LPCM as it is too (96 kHz 24-bit up to stereo; it takes 4.6 Mbps, which comes off the video's
bit rate, and Check Project warns when it and a video used as it is pass the limit together). A 20-bit WAV goes on
as 24-bit.
On a Blu-ray a WAV of 16, 20 or 24 bits at 48, 96 or 192 kHz is LPCM as it is, up to eight channels and 27.648 Mbps
(24-bit 192 kHz up to 5.1), on its speakers: mono, stereo, front left and right with a center and/or surrounds (one
back center, or a pair of back or side ones), 5.1, 7.0 and 7.1. Speakers a Blu-ray has no layout for, such as 2.1,
3.1 and 4.1, go on the 5.1 layout (missing speakers silent, a single surround in both surrounds 3 dB down), and 6.1 (and
seven channels that name none) on the 7.1 layout (the back center in both back speakers 3 dB down). The more the sound takes, the lower the video's peak bit rate (the stream
carries 48 Mbps).
On a PAL DVD a 48 kHz MPEG-1 Layer II file (`.mp2`, `.mpa`) goes on the disc as it is too (on an NTSC DVD and on a
Blu-ray it is converted: an NTSC player need not play MPEG audio).
When a video file holds several sound streams (an MKV with two languages, say), a timeline made of it gets an audio
track for each (up to 8); see 5.4 for choosing which stream a track plays. When the file names its streams' languages
(an MKV's Language, an MP4 / MOV track's language, a TS / M2TS stream's language descriptor), each track takes its stream's language and the disc names it so.
A file whose streams are all English, or name none, is taken to be at its default and gives no language (the tracks
take the disc's own).

DV from a camcorder, as the AVI a computer captured (type 1 or type 2), as a raw `.dv` / `.dif` file, in a QuickTime
movie (`.mov`, as iMovie and Final Cut wrote it), in a Matroska file (`.mkv`) or in an MXF file (`.mxf`, such as a P2 card's), is read by DiscCraft's own decoder: NTSC (4:1:1), PAL (4:2:0) and DVCPRO's PAL (4:1:1), 4:3 and 16:9. It is converted for the disc
with its fields kept in their order, read from the DV frames' own flag (usually the lower field first; a frame marked
upper field first or progressive is followed). A type 2 AVI's sound is its PCM stream. The sound inside the
DV frames (a type 1 AVI, a raw DV file) is read whichever way the camera recorded it: 16-bit (48, 44.1 or 32 kHz) or
12-bit 32 kHz. A camcorder's 12-bit sound 2 (the pair kept for audio dubbing), when it was recorded, is the file's second
sound stream. DVCPRO50 (4:2:2, 50 Mb/s) is read too (its CH3 / CH4 are the second sound stream), and DVCPRO HD (100 Mb/s:
1080/60i, 1080/50i, 720/60p, 720/50p): its horizontally squeezed picture (1280 × 1080, 1440 × 1080, 960 × 720) is shown
16:9, scaled down for a DVD and kept HD on a Blu-ray, and its pairs CH1 / CH2 to CH7 / CH8 are the first to fourth sound
streams.

MPEG-1 and MPEG-2 video in an AVI (as some capture cards and converters wrote it) is read too, with the AVI's sound,
and converted for the disc.

SD ProRes whose frames leave the color matrix unsaid (as ffmpeg writes it by default) is read as BT.601, as its file
description says.

A file cut short (a copy or a download that stopped, a recording that stopped) opens as long as what it holds: a
Matroska file (sound alone too), an MP4 or MOV (to the last picture it holds; a fragmented one too, even when it is
cut inside a fragment), an AVI (up to its last whole frame) and a FLAC file.

SVG is drawn at the size it is shown, so it does not blur. Subtitle text is read as UTF-8 / UTF-16 / Shift_JIS.

When an EffectCraft project (`.ecproj`) has several compositions, choose the one to use under **Composition** in
the asset's properties (without a choice, the composition that was open in EffectCraft). Import the same file once
more and each asset can use a different composition.

A DTS file (`.dts`) goes into a DVD's or a Blu-ray's audio track as it is, without decoding (48 kHz, up to
1509.75 kbps). It is silent in the Monitor and the preview.

### 4.3 About media

- The row in the Project panel shows the size, frame rate, length and whether a conversion is needed
- A video's Properties also show its **Field type**, as Encore words it: **No Fields (Progressive Scan)**, **Odd
  Field First** or **Even Field First** (read from the headers of MPEG-2 and H.264 video, H.264 from its first picture's; interlaced H.264 in MP4
  and MKV is shown as odd field first)
- Media that does not fit the format is converted automatically at build time (audio to Dolby Digital (AC-3)
  192 kbps stereo or 448 kbps 5.1; the video bit rate is chosen to fit the disc, up to 9.8 Mbps by default)
- MPEG-2 video that already fits a DVD is not converted: elementary streams (`.m2v`), program streams with
  video and sound together (`.mpg` / `.vob`; their AC-3 sound as it is), and 704×480, 352×480 and 352×240 video
  (576 / 288 lines for PAL) are all used as they are. An HD Blu-ray runs no conversion for DVD
- **Edit ▸ Edit Original** (Ctrl+E) opens the media in the application that made it (PhotoCraft for images,
  SoundCraft for audio, FilmCraft or EffectCraft for video). It is read again automatically when you save
- The Project panel's right-click menu has **Replace Asset…** (tell it where offline media is now) and
  **Show in Explorer**
- **Transcode Now**, in the right-click menu or under **File ▸ Transcode**, converts that media ahead of the build. It runs in the background (the
  status bar shows how far it is), and you can go on editing meanwhile. When it is done the transcode status becomes
  "Transcoded", and the build uses that conversion. The conversion is kept beside a saved project in
  `<project name>.cache`, or inside the Build panel's destination for a project not saved yet. While Transcode Now or
  Render runs, a build cannot be started (wait for it, or stop it in the Progress panel). It cannot be chosen for media that needs no conversion, nor for media whose picture cannot be decoded (what cannot
  be decoded cannot be converted either). **Revert to Original** throws a finished conversion away, so the status is
  "Untranscoded" again (the next build, or Transcode Now, makes it anew). **File ▸ Transcode ▸ Transcode All**
  converts ahead everything the project's build would convert
- **File ▸ Locate Transcoded File ▸ DVD… / Blu-ray…** (also in a video's right-click menu) points the video at the
  files it was already converted to for that kind of disc: choose the video (for a DVD, MPEG-2 such as `.m2v`), then
  its sound (`.ac3`, `.wav` …; Cancel for none). A build of that kind then uses those files as they are in place of
  the original, so the original may even be gone (useful after deleting the source media, or for files converted with
  another program). The transcode status becomes "Transcoded"; **Revert to Original** forgets the located files.
  The located files are found again when the project is moved together with them
- **Window ▸ Metadata** shows and edits the XMP metadata of the selected asset's file (of a timeline: its video's),
  laid out as in Encore. At the top the search field, then a row with the file's name and **Reload**. Below, the 12
  schemas are always listed (Dublin Core, Basic, Rights Management, Media Management, Basic Job Ticket, Paged-Text,
  Dynamic Media, Adobe PDF, Photoshop and the three EXIF schemas; grayed while no asset is selected), and each lists
  every one of its standard properties when opened, whether the file has a value or not (Dublin Core's 14, from
  Contributor to Type). The properties Encore edits have an edit box (lists such as Creator or Subject separated by ;,
  the rating chosen from a list, Marked a check box), the others show their value (dates as "11/10/26, 21:44:09"), and
  a structure opens with ▸. Leaving a box or pressing Enter writes that property at once (an empty one removes it),
  and every other property stays as it was written. It goes into the sidecar when there is one (`name.xmp` or
  `name.ext.xmp` beside the media, also read before the file itself); into the file itself for a PNG, JPEG or MP4
  (where XMP keeps it; an MP4 gets it at its end, so its video data does not move); else (MOV, MPEG, PSD and others)
  into a new sidecar `name.xmp` (`name.ext.xmp` when another file has the same name). Schemas the panel does not know
  follow under their namespace, shown only. The search field keeps the properties whose name or value has the text.
  The commands are `asset.getMetadata` and `asset.setMetadata` (properties named as `dc:title`)
- **Window ▸ Progress** (F10) shows what a build or Transcode Now is converting and how far it is, the list of the
  files it still has to convert (each goes from the list when it is done), and the media files being read in the
  background. **Stop** stops the conversions (each gives up at its next picture): the build or Transcode Now ends as
  stopped, a conversion that had finished stays, and the one that was cut off is made anew next time. Converting
  sound stops between its chunks, and a build also ends between its other steps: while a title is multiplexed (at its
  next VOBU on a DVD, its next unit on a Blu-ray), between the files of the ROM content, before the image is written,
  and while it is being written (what was written of it is deleted)
- **Transcode Settings…**, in the same menus, is laid out as Encore's. On the left, **DVD Transcode** has the
  **Quality Preset** for a DVD, and **Blu-ray Transcode** has the **Codec**, **Dimensions**, **Frame Rate** and **Field**
  and the **Quality Preset** for a Blu-ray. On an HD Blu-ray the codec, dimensions and frame rate choose the format
  this video's titles are made in, which can differ from the project's (a 720p59.94 video on a 1080p23.976 disc,
  say): every format can be MPEG-2 or H.264 (MPEG-2 first, as in Encore), each choice offers what goes with the
  others (the dimensions, then the frame rates of those dimensions, from the smallest), the field follows from them,
  and the presets in the list are that format's in that codec. **Use Project Settings** in the preset list puts the
  video back to the project's format and codec at the automatic rate. A video that goes on the
  disc in the chosen format as it is shows **Don't Transcode**. An SD Blu-ray's titles are all the project's format,
  so the rows are grayed there (**Transcode Defaults…** on the right opens the project settings where it is
  chosen). On the right are **OK**,
  **Cancel**, **Edit Quality Presets…**, **Transcode Defaults…** and two checkboxes for how the video's conversions
  (for either kind of disc) make their pictures. **Use Maximum Render Quality** scales with a sharp filter (Lanczos): a
  picture made smaller keeps fine detail (thin lines, a fine pattern) from shimmering and stays crisp (an interlaced
  video whose height changes is first made into pictures at its fields' moments), and a picture made larger is interpolated with the same filter; it is on
  unless turned off (Encore's is off): HD video made into a DVD came 2 to 3.4 dB clearer for 1 to 3 % more time. **Use Frame
  Blending**: when the disc's frame rate differs from the video's (24 fps on a 29.97 DVD, say), a picture that falls
  between two of the video's frames mixes them by how near it is to each, instead of showing the one before it
  again. The first is on at first and the second off, and changing one makes a new conversion. The same two preset lists are combos in
  the Properties panel when a video asset is selected, with the two checkboxes under them shown gray as in Encore
  (they are changed here, in Transcode Settings), and the Transcode Settings columns show the preset's name. The
  Properties panel's **Blu-ray Transcode** combo is Encore's whole list, as in Encore: every Blu-ray preset of the TV
  standard's formats in both codecs, the DVD presets and SD's, by name, then **Automatic: <format>** for each format
  and codec, and **Automatic** (the project's format and codec) at the end; picking one sets the video's format,
  codec and rate together. What the project cannot make is gray, with the reason on it (SD titles on an HD Blu-ray
  or HD ones on an SD Blu-ray, an SD Blu-ray in the other codec, a DVD preset but on an SD Blu-ray in MPEG-2, film)
- A DVD's quality presets are Encore's for the TV standard: on an NTSC project first the film ones, **NTSC DV 23.976
  High quality 4Mb VBR 2 Pass**, **7Mb VBR 2 Pass**, **8Mb CBR 1 Pass** and **NTSC DV 23.976 Low quality 4Mb CBR 1
  Pass**, then **NTSC DV High quality 4Mb VBR 2 Pass**, **7Mb VBR 2 Pass**, **8Mb CBR 1 Pass**, **NTSC DV Low quality
  4Mb CBR 1 Pass** and **NTSC Progressive High quality 7Mb VBR 2 Pass** (PAL ones for a PAL project, without the
  23.976 ones), then your own presets, then **Automatic** (the default: the build gives the titles the rate that fits
  them to the disc). A 23.976 preset makes film: the video's pictures at 23.976 a second, progressive, shown by 3:2
  pulldown (soft pulldown: the player repeats fields as the pictures say, so the disc plays at 29.97 and holds a fifth
  fewer pictures, each with more bits). "High" / "Low" quality is how hard the encoder looks for movement (Encore's
  quality, 5 and 2): a "Low quality" preset searches a smaller range, to whole pixels only, so it converts faster
  and the picture is a little worse at the same bit rate. Converted MPEG-2 video (a DVD's, and an HD Blu-ray's at
  1080i) is coded in GOPs of I, P and B pictures: two B pictures between the reference pictures as Encore's, fewer
  where the picture moves fast (the encoder looks ahead at the pictures and takes whichever predicts them for fewer
  bits); film too, each picture repeating a field by its place in the 3:2 pulldown. A preset sets the video bit rate (used for that video whatever the others get; the others share what it
  leaves of the disc, and the size estimate counts it), how it is kept and the sound:
  **VBR, 1 Pass** (the rate averages the bit rate, up to the maximum; Automatic uses it too. MPEG-2 first looks quickly
  over the whole clip, writing nothing, in the first 20 % of the progress bar, so it keeps bits for the hard scenes to
  come: the conversion takes about 1.5 times as long as without that look, about twice for HD video made into a DVD,
  nearly as long as two passes), **VBR, 2 Pass** (the whole video is gone
  through once to measure it, writing nothing, then converted giving hard scenes more of the bits and easy ones
  fewer; it takes twice as long, and the progress bar runs once over both passes) or **CBR, 1 Pass** (the bit rate
  is also the maximum); and **Dolby Digital** (192 kbit/s stereo, 448 kbit/s 5.1) or **PCM** (the converted 48 kHz 16-bit
  sound as it is, 1.536 Mbit/s for stereo and 4.608 Mbit/s for 5.1: it takes more of the disc and leaves that title's video less of the 9.8 Mbit/s; it covers the
  video's own sound and an audio track made of it, also moved, trimmed or of several clips; the Properties panel
  shows it). A video that goes on the disc as it is shows **Don't Transcode**; a preset picked for it converts it
  all the same at the preset's settings (as in Encore; a DVD preset on a DVD, a Blu-ray one on a Blu-ray, also for
  H.264 that a Blu-ray takes as it is), and **Don't Transcode** puts the file back on as it is. The DVD and Blu-ray
  columns each tell whether the video would go on that kind of disc as it is. Changing the preset makes a new conversion (the old one's status goes
  back to "Untranscoded")
- A Blu-ray's quality presets are Encore's for the project's format: **High Quality** (25 Mbit/s, peak 30), **Long
  Form** (9 Mbit/s, or 8 for a progressive format, peak 11) and **Maximum Quality** (35 Mbit/s, peak 35 for H.264, 40
  for MPEG-2), named as Encore names them ("1920x1080i 29.97 High Quality MPEG-2", "1920x1080p 23.976 Long Form
  H.264"), then **Automatic: <format>**. An MPEG-2 Long Form preset searches a little less for movement
  (Encore's quality 3); H.264 has no such setting. A Blu-ray uses only this setting, a DVD only the DVD one
- **File ▸ Transcode ▸ Edit Quality Presets…** keeps presets of your own (up to 32, for every project): a name, a
  video bit rate, **DVD** or **Blu-ray**, an encoding (VBR 1 pass / VBR 2 pass / CBR), the sound (Dolby Digital /
  PCM; a DVD preset's) and the quality (1 to 5, as above; 5 for a new one). A DVD preset is listed after the built-in
  DVD presets. A Blu-ray preset has a **Peak** rate as well (the most a moment of the video may take) and is listed
  after Encore's Blu-ray presets, for every Blu-ray format; its encoding works for H.264 and MPEG-2 alike (VBR 2
  pass goes over the video twice, the first time only to measure it; CBR keeps the rate at the bit rate)
- **Edit ▸ Update Markers from Source (Replace All Markers)** (Ctrl+F) takes the chapter points of the timeline in
  the viewer away and puts the chapters of its video file (MKV, MP4) in their place; a file without chapters changes
  nothing
- **File ▸ Render ▸** makes things ahead of the build, into the cache the build uses: **Project** (every video and
  slideshow that has to be converted, as Transcode All), **Motion Menu** (the selected motion menu's pictures) and
  **Slideshow** (the selected slideshow). The build then takes them as they are. Any change to the project makes a
  motion menu anew. An HD Blu-ray's motion menus are made at its HD size
- **Interpret Footage…**, in the Project panel's right-click menu, says what shape a video's pixels are. **Use the
  asset's pixel aspect ratio** (the default) takes what the file says (a 4:3 or 16:9 SD AVI, Motion JPEG, uncompressed
  or DV, says it in its OpenDML header); **Specify pixel aspect ratio** chooses one of
  Square Pixels (1.0), D1/DV NTSC (0.9091), D1/DV NTSC Widescreen 16:9 (1.2121), D1/DV PAL (1.0940), D1/DV PAL
  Widescreen 16:9 (1.4587), Anamorphic 2:1 (2.0), HD Anamorphic 1080 (1.333) and DVCPRO HD (1.5). Use it for a file
  that is shown squeezed or stretched because it says the wrong thing (or nothing) about its pixels. The thumbnail,
  the Monitor and the conversion all follow the choice (bars are added where the picture does not fill the frame),
  and a conversion already made is made anew. A new timeline of the video is 16:9 or 4:3 by the chosen shape;
  timelines made before keep theirs. A video that goes on the disc as it is (DVD-compliant MPEG-2) is not changed,
  but goes on saying its timeline's shape: on a 16:9 timeline a file that says 4:3 is marked 16:9 on the disc (and
  the reverse), only those few bits of its headers changed in a copy in the build's cache
- For a picture, **Interpret Footage…** offers **Ignore alpha channel**: a picture with transparent parts (a PNG,
  say) is drawn in its own colors without its transparency (in a menu the background does not show through it; as
  a slide it is not laid over black). Use it for a picture whose alpha is broken or hides its colors. A picture's
  pixel aspect ratio can be chosen too, as a video's. Of its own, a picture the size of a DVD frame (720×480, 720×486,
  720×576) has SD pixels, as in Encore ("SD NTSC (0.9091)"): as a slide it fills a 4:3 DVD frame pixel for pixel; any
  other picture has square pixels unless its file says otherwise. The preview shows slides in the same shape
- Media in use cannot be deleted. Taking an item out of use sets the links to it back to Not Set
- **Copy** and **Paste** (Ctrl+C / Ctrl+V) and **Duplicate** (Ctrl+D), in the Project panel's right-click menu or the
  **Edit** menu, make a copy of a menu (with its pages), a timeline, a
  slideshow, a playlist or a chapter playlist. The copy is named with a number ("Name 2") and goes in the same folder.
  Its links to other items are kept, and a link it had to itself points at the copy

## 5. Making a timeline

### 5.1 Creating

Select a video asset and choose **File ▸ New ▸ Timeline** (Ctrl+T), or **Timeline ▸ New Timeline**.
With no video selected, an empty timeline (named **Timeline 1** and so on) is made and opens in the Timeline panel.
Drag a video from the Project panel onto an empty timeline and it becomes the first clip. A timeline without video is
an error in the project check (it cannot be built).

For a work edited in FilmCraft there is **Timeline ▸ New Timeline from FilmCraft Sequence…**.
**Timeline ▸ Import FilmCraft Markers…** adds the sequence's markers to the open timeline as chapter points.

### 5.2 Several video clips

Drag another video onto the Timeline Viewer and it is butted on right after the clip before it, with a chapter at
the join (up to 99 clips in one title). As in Encore, the clip's sound goes beside it: on the audio track of the
clips' sounds (the sound of the clip before is cut at the join), or on a new Audio 1 when the timeline had no audio
track. A title of several clips without any audio track plays each clip's own sound, in the preview and on the
disc. A clip and its sound beside it are linked, as in Encore: trimming, moving or removing the clip does the same to
its sound, and the sound of the clips after it moves with them. Drag a clip's edge to trim it; on MPEG-2 that goes on
the disc as it is, the cut snaps to the start of a GOP.

- MPEG-2 clips that need no conversion pass through as trimmed
- Clips that need a conversion (H.264 and the like) can be joined and built too, and on a DVD (and an SD Blu-ray)
  they are trimmed to the very frame: the conversion starts a GOP there. Moving a trim converts the file again at the
  next build
- On an HD Blu-ray, H.264 that goes on the disc as it is (5.1) is trimmed at its key pictures; any other clip is
  encoded to H.264 and joined at IDR pictures, so it is trimmed to the very frame
- The first clip can be removed too (the second becomes the new first)
- Drag a clip's body left or right to move it. The gap this leaves in front of it plays black on the disc
  (playback in the Monitor skips gaps). Clips cannot be put over their neighbors
- Right-click a clip: **Clear Video Clip** removes it and leaves its place empty (the clips after it stay where they
  are, and their chapters with them); **Ripple Delete** removes it and moves the clips after it up into its place. A
  title's only clip stays
- Click a clip (video or audio) to choose it: it is outlined in white. **Edit ▸ Clear** (Delete) then clears it (a video
  clip as Clear Video Clip; an audio clip is taken off its track, the track itself when it was the only clip), and
  **Edit ▸ Ripple Delete** (Shift+Delete) removes a chosen video clip and closes up its place. Without a chosen clip,
  Ripple Delete takes the clip under the playhead. A click on no clip, or on a chapter point, lets go of the clip
- Program stream clips (`.mpg` / `.vob`) snap chapters and trims to GOP starts as well

Audio and subtitle media dropped on the Timeline Viewer go into the first audio / subtitle track.

### 5.3 Chapter points

- **Timeline ▸ Add Chapter Point** (`*` on the numeric keypad) at the playhead
- The flags under the ruler of the Timeline Viewer can be dragged
- **Add Chapter Points at Interval…** (5 minutes by default) sets many at once
- Chapters inside an mkv or mp4 become the chapter points (with their names) of a timeline made of that file. Later,
  use **Timeline ▸ Import Chapters from Source**
- Select a flag and **Edit ▸ Clear** (Delete) removes that chapter
- Buttons, end actions and other links to a chapter, chapter playlist entries and parental chapters stay on their
  chapter when chapter points are added, moved or removed before it. When the chapter itself is removed, its
  links become not set (the project check lists them) and its chapter playlist entries go
- Name a chapter in its properties (an empty name shows as "Chapter N"). **View ▸ Show Chapter Names** (Ctrl+8)
  shows the names on the timeline
- **Timeline ▸ Set Poster Frame** (Shift+numeric keypad *) sets the poster frame to the picture at the playhead

A DVD takes up to 99 chapters in a title. For a menu of scene buttons that show these chapters, see
[scene-selection menus with pictures](#141-a-scene-selection-menu-with-pictures).

### 5.4 Tracks

**Timeline ▸ Add Audio Track… / Add Subtitle Track…** add one track at the bottom;
**Remove Audio Track / Remove Subtitle Track** remove the bottom one. The **Disc** panel (the same as the properties
with nothing selected) sets the audio track heard and the subtitle shown by default. In the Monitor, the speaker
button in a track's header chooses the track you hear.

When a track's file holds several sound streams (an MKV's languages, a camcorder's second stereo pair), right-click
the track ▸ **Sound Stream** ▸ **Stream 1**, **Stream 2**, … chooses which one the track plays; the disc and the Monitor
play that one. A timeline made of such a file starts with a track for each stream. A track playing the second
stream or a later one shows it after its clip's name: **(Stream 2)**.

An audio track's clip can be dragged left and right to move where it starts (by frames). The track is silent up to
there. A Dolby Digital (AC-3) file only gets silence of its own form in front and is not re-encoded; a WAV stays PCM
with the silence in front; other sound gets the silence and is converted to Dolby Digital. A DTS track cannot be moved (the build reports an error; move it back to
the start).
Drag a clip's left or right edge to trim it (by frames): the sound that stays keeps its place, so trimming the head
moves the clip's start along with it; dragging an edge back out restores what was trimmed, up to the file's head and
end. A trimmed Dolby Digital file is cut at its own frames (32 ms) and not re-encoded; a trimmed WAV stays PCM; other
sound is cut and converted to Dolby Digital; a DTS track cannot be trimmed. The Monitor and the previews play the trimmed part.
A track holds several clips (up to 99): right-click the track where the clip is to start and choose **Add Audio Clip
Here ▸** and a sound file of the project, or drag a sound file from the Project panel onto the track's row (wherever
it is dropped on the row, it is butted on to the end of the track's last clip, and a line marks that place; dropped
anywhere else it becomes a new track). Each clip shows its own
file's waveform. Clips do not go over one another: a clip that would is refused, a clip
dragged along the track stops at its neighbors, and an edge does not pass the clip next to it. **Clear Audio Clip**
(right-click a clip of a track that has several) takes one off. On the disc the track is one stream: each clip's
part of its file where the clip is, silence between; PCM when every clip is a WAV; Dolby Digital clips of one form
(the same bit rate and channels) are joined by their own frames, not re-encoded (each placed to the nearest 32 ms);
any other mix is decoded and made Dolby Digital (a DTS file cannot be one of several clips). The Monitor and the previews play the clips in their places too.

The limits are 8 audio tracks and 32 subtitle tracks.

### 5.5 End action, override, remote menu

The timeline's sheet in the Properties panel has the same three link fields as Encore, and a field for the Blu-ray
pop-up menu.

| Field | Meaning |
|---|---|
| End Action | Where to go after it has played to the end (a menu, another timeline, a slideshow, a playlist, nothing) |
| Override | Where to go after the end action's target has finished (a flow like warning → feature → extras menu) |
| Remote Menu | The menu the remote control's Menu button shows |
| Pop-up Menu | On a Blu-ray, the menu shown over the video by the remote control's Pop-up Menu button while the timeline plays. Only menus with **Set as Blu-ray Pop-up Menu** are listed ([Blu-ray](#1410-blu-ray)) |

Links can be set in five ways ([five ways to link a button](#147-five-ways-to-link-a-button)). The three quickest:

- Drag the circle to the left of the field (the pick whip) onto an item in the Project panel, a box in the
  Flowchart, a chapter marker in the Timeline panel (that chapter) or a button in the Menu viewer (that button).
  While you drag, a gold line runs from the circle to the pointer; a target a drop links to is marked gold, and the
  line turns red where it cannot link (Esc cancels). Hold it near the edge of a list or the Flowchart to scroll
- **Object ▸ Specify Link…** (Ctrl+L) and choose in the dialog
- Drag from node to node in the Flowchart

## 6. Making a slideshow

**File ▸ New ▸ Slideshow** (Ctrl+G) makes an empty slideshow; drag images onto the Slideshow Viewer.
Selecting several images and choosing **File ▸ Import ▸ Slideshow…** (Shift+Ctrl+G) makes one too (named after
the first image, with the default slide length of 6 seconds).

| Setting | Contents |
|---|---|
| Slide duration | 6 seconds by default. Entered as a timecode (00;00;06;00 for NTSC) |
| Scale | Scale and Crop to Fit / fill / no scaling |
| Transition | None / Cross Dissolve / Dip to Black / Wipe. 0.1 to 10 seconds long (2 seconds by default). Each slide can have its own |
| Manual advance | When on, each slide waits until the viewer moves on with the remote control. The same check box in a selected slide's sheet holds that slide only |
| Pan & Zoom | With **Pan & Zoom** on in a slide's properties, the picture moves slowly while the slide is up (Pan: None / Pan Left / Pan Right / Pan Up / Pan Down; Zoom: Zoom In / Zoom Out / None). The slideshow's **Random Pan & Zoom** gives a motion to every slide that has no setting of its own |
| Create Subtitle | Makes subtitles from each slide's name and description (**Include** also takes the next slide's name). Each slide can choose its highlight (group), stroke and alignment; the colors come from the slideshow's color set |

Drag slides to reorder them; **Edit ▸ Clear** (Delete) removes them. Adding audio lets you fit the length to it (drag the circle below the audio list, the pick whip, onto audio in the Project panel to add it).
Write a slide's name and description in its properties (as subtitles they also become the disc's chapter names).

## 7. Playlists and chapter playlists

### 7.1 Playlists

**File ▸ New ▸ Playlist…** makes one with a name; drag items (timelines, slideshows) into its properties.
Items can be moved up and down, removed, and opened with a double click. A menu button can link to a playlist.

### 7.2 Chapter playlists

Select a timeline and choose **Timeline ▸ New Chapter Playlist**. It makes a list of the timeline's chapters in the
order they are to play (so extras can be watched in any order).

- Choose **Sequential / Random / Shuffle** (random and shuffle work on Blu-ray as well)
- In the Chapter Playlist Viewer, pick chapters in the left table (the master timeline's) and press **Add →** (a
  double-click adds one). **Shift+click** picks a range, **Ctrl+click** adds or drops one more, and **Ctrl+A** over the
  table picks them all; they go in together in chapter order, and one undo takes them back. In the right table, pick an
  entry and press **Remove** (or double-click it), and **Up / Down** to reorder
- An entry's target can be changed, and chapters of other timelines can be added
- The Chapter Playlist Viewer previews it

### 7.3 Chapter index

**Menu ▸ Create Chapter Index** makes a menu with a button for each chapter.

- When the menu open in the viewer has chapter buttons, the remaining chapters are assigned after the buttons
  already linked (in this case at least one chapter button must be linked to a timeline)
- Otherwise it makes a menu with a button for each chapter of the selected timeline (DiscCraft's own way)
- **Create Multi-Page Chapter Index** splits them 6 buttons to a page and adds **Previous / Next** buttons
- The Library's **Chapter Pages** (text buttons) and **Scene Pages** (video thumbnail buttons) are multi-page chapter
  index templates (DiscCraft's own) with six chapter buttons and **Previous / Main Menu / Next** buttons. Make a new
  menu of one, link its first chapter button to a timeline, and **Create Multi-Page Chapter Index** makes the pages.
  The layout stretches to the disc's frame, so they serve SD (4:3 or 16:9) and HD alike
- When the menu open in the viewer has chapter buttons, **Create Multi-Page Chapter Index** uses it as the template
  for every page: the menu is filled as above and gets more pages for the chapters its buttons do not reach (pages
  of the same menu, as Encore makes them: page 1, page 2, … after the menu itself, page 0), each page going on where
  the page before stopped. A button of the type **Next** links to the page
  after and a button of the type **Previous** to the page before. What a page has no use for is taken off it: the
  chapter buttons past the last chapter, the Next button of the last page and the Previous button of the first (a
  Previous or Next that already links somewhere else, such as back to the main menu, is kept)
- A page holds up to 18 chapter buttons

## 8. Making menus

### 8.1 Ways to make one

| Way | Result |
|---|---|
| **File ▸ New ▸ Menu** (Ctrl+M) | An empty menu, with the same guides as Encore |
| **File ▸ Import ▸ Menu…** (Shift+Ctrl+I) | Makes a menu from a PSD / `.pcraft`. Groups whose names start with `(+)` become buttons |
| **New Menu** on a **Library** preset | Made from one of DiscCraft's own templates |
| **Menu ▸ Add New Page** | The next page of the open menu (same background and settings). A page is an empty menu of its own: put its buttons on it. In the Menus panel a menu with pages is still one row, and the button table under it lists the buttons of every page with a **Page Number** (0 for the first page); choosing a button's row shows its page in the viewer. The viewer's tab says which page is open, and the arrows under the viewer go from page to page. The Layers panel shows them as Encore does, as `(#) Page n` groups above the first page's layers (the last page on top): a click on one shows that page, and its arrow opens it to the page's own layers. A menu made from a PSD lists the PSD's own layers, as Encore does (their names, the groups inside groups, the eye of a hidden layer, the mark of a `(+)` button set; at first only the shown page's `(#)` group is open, and a group opened or closed stays so from page to page): a click on a button set, or on a layer inside one, selects its button, and the set's eye hides the button. Texts, images and buttons added in DiscCraft are listed above the PSD's layers. A link reaches a page through its menu's name ▸ **Page n** in the link lists. On a Blu-ray the pages are one menu, as Encore builds them: going from page to page only changes the buttons and what the page draws, while the background video and the menu's sound play on without starting again. That needs pages that share the first page's background, sound, duration and loops (as **Add New Page** makes them), up to 254 pages, however much they draw; otherwise each page is built as a menu of its own and turning a page starts it from the beginning. A pop-up menu's pages pop up together over the title ([Blu-ray](#1410-blu-ray)). On a DVD each page is always a menu of its own |

The first menu made becomes **First Play** and the **Title Button** automatically.

The rules for PSD layer names: a group starting with `(+)` is a button (so are the `(+#)` chapter, `(+>)` next page
and `(+<)` previous page buttons of a chapter index Encore made, which come in with those kinds); `(=1)` / `(=2)` / `(=3)` are the button's
highlight (subpicture), drawn in colors 1 / 2 / 3 of the menu's color set; `(%)` is a video thumbnail button; `(^)`
is auto activate. With the color set on **Automatic**, the colors come from the layers, as in Encore: the first
button's layer colors (each layer's last opaque pixel) become highlight group 1 and the next button with different
colors group 2; buttons with the same colors share that group, and any others use group 1. A color a button has
no layer for is a light tint at 47 %. As in Encore, a button covers all the layers of its set, hidden ones too, and
shows only its own highlight layers when it is selected: a set without them (a picture laid out as a button) shows no
highlight. (A button made in DiscCraft without a subpicture or text highlight gets a frame instead.) Moving, resizing,
flipping or rotating a button moves its set's picture with it, as in Encore; layers above the button sets in the PSD
(a shade over the whole menu, say) stay on top of the buttons.
The names DiscCraft gives the layers of a PSD or PhotoCraft file it writes (the background, highlights, video
thumbnails, texts, pages) and the names it makes up in a project (a button added without text, a chapter without a
name of its own, a chapter index's Previous / Next) are in the display language.

A group at the top of the layers whose name starts with `(#)` is a page of the menu, as in Encore: the menu gets a
page for each such group (the lowest first; the name after `(#)` does not matter), with the buttons in the group.
A hidden page group is no page, as in Encore. A page shows only the buttons in its group: the group's other layers
(pictures and text that are not in a button's set) are left out, as Encore leaves them out of its Blu-ray menus. Put
such art in a button's set, or outside the page groups to have it on every page.
The `(+)` groups outside the page groups are the first page's buttons, and the layers outside them that are not
buttons are shown on every page. If no buttons are outside the page groups, the lowest page group is the first page
(Encore keeps an empty first page there). On a Blu-ray these pages turn without starting the background again.

Layer styles in the PSD (a stroke, glows, shadows and the rest) are in the menu's picture as they look in the PSD.

With **Export Highlights in Rich Color** (the menu's **Basic** properties) on, a Blu-ray shows those layers in their
own colors instead — gradients and soft edges as they are, as Encore does. A button with only a `(=1)` layer shows
it when selected and when activated; a button with `(=2)` or `(=3)` layers shows `(=1)` in the normal state, `(=2)`
when selected and `(=3)` when activated (nothing in a state whose layer it lacks). The Menu Viewer's **Normal** /
**Selected** / **Activated** buttons show them the same way; the Project Preview keeps the color set's colors, as Encore's
preview does. A DVD's highlights stay in the color set's colors.

### 8.2 Buttons

- **Menu ▸ Add Button**, or select existing text / an image / a shape and **Object ▸ Convert to Button** (Ctrl+B)
- Drag to move, use the handles to resize, Shift to select several
- **Object ▸ Align / Distribute / Arrange** (Bring Forward Ctrl+], Bring to Front Shift+Ctrl+], Send Backward
  Ctrl+[, Send to Back Shift+Ctrl+[). With **Align Relative to Safe Area** on, the safe area frame is the reference
  instead of the canvas
- **Cut / Copy / Paste / Duplicate** (Ctrl+X / Ctrl+C / Ctrl+V / Ctrl+D), **Clear** (Delete). A copy keeps the name,
  the link and the look (effects, text format, drop shadow, subpicture, video thumbnail, PSD button set), also when
  pasted into another menu
- Up to 36 buttons in a menu. The **Default Button** (the one the remote control's arrows highlight first) is set
  in the properties or by right click
- A 16:9 DVD menu of up to 18 buttons also gets highlights for a 4:3 television, which shows the menu letterboxed
  (as Encore makes one). With more buttons the menu still works on a 16:9 television, but on a 4:3 one the
  highlights are not on the buttons; the check warns (Encore turns the buttons past 18 into objects)
- Buttons may overlap while you edit, but **their highlights do not overlap on the disc** (overlapping buttons get a
  red frame and the check reports "Buttons overlap.")
- **Object ▸ Convert to Object** turns a button back into text
- **Object ▸ Convert to Replacement Layer** (Ctrl+J) makes the selected image or shape a replacement layer, shown
  as **(!)** in the Layers panel. A still dragged from the Project panel onto it takes its place, scaled to fit the
  layer with its own shape and centered, keeping the layer's opacity, shadow and turn (anywhere else a still becomes
  a new layer). **Convert to Object** makes it an ordinary layer again
- **Window ▸ Character** (F3) shows the character settings of the selected text or button on their own (the same rows
  as in the Properties). With nothing selected it shows those of the next text you type (as in Encore): its size,
  color, font, style and format; a text then made with the Text tool gets them (in the one undo step that adds it).
  **Reset** puts them back to the defaults. **Kerning** is **Metrics** (the font's own pairs) or, as in Encore, a
  number from the list (−100 to 200) or typed (−1000 to 1000, in 1/1000 em) that changes the room between every two
  characters. **Tsume** (0 to 100 %) takes that share of the blank around Japanese characters out, as each glyph
  of the font has it (measured from its outline): between two kana or kanji the blank after the one and before the
  other, and the blank side of a full-width punctuation mark. **Mojikumi** sets how
  wide full-width punctuation (、。「」（） and the like) is: **None**, **Half-width punctuation** (all of it),
  **Half-width punctuation at line ends** (only the mark that ends a line), and the two full-width sets (as the font
  sets it). In vertical text tsume takes the usual blanks of a Japanese font (about a tenth of an em). **Kinsoku** sets where the
  lines of a paragraph text may not break: **None**, **Strong kinsoku** (no line starts with a closing bracket, a
  punctuation mark, a small kana or the long vowel mark; none ends with an opening bracket) or **Weak kinsoku** (the
  same without the small kana and the long vowel mark). **Kinsoku method** sets how a character that may not start a
  line is kept off it: **Push In First** (the default) takes it into the line above when it fits in the blank half
  of a full-width punctuation mark (a full stop, a comma or a closing bracket reaches a little past the end), else
  it takes the character before it down with it; **Push Out First** takes the character before it down, and takes
  it in only when the line has no place to break; **Push Out Only** always takes the character before it down.
  **Hanging punctuation** lets a full-width comma or full stop (、。，．) that does not fit hang past the end of the
  line. DiscCraft does not squeeze the line to make room, and a hanging mark counts in the line's alignment
- **Paragraph text**: drag with the Text tool (or the Vertical Text tool) instead of clicking, and the text gets a box
  as wide as the drag (a vertical text: as tall) in which its lines wrap; a text's **Wrap: At a width** in the
  Properties does the same and sets the width. Lines break at spaces and between Japanese characters, by the Kinsoku
  setting; the lines you break yourself stay. The box is drawn as wide as it is set whatever is in it, and the
  alignment is inside it. Select the text and drag the white handle on the right edge of its box (the bottom edge
  for vertical text) to make the box wider or narrower; its width in the Properties does the same. **Box height**,
  under it in the Properties, or the white handle in the middle of a horizontal box's bottom edge (of a vertical box's
  right edge, where it is how wide the columns may reach), gives the box a height too: it is drawn that tall, and the
  lines below it are left out, on the disc as well (a vertical text: the box is drawn that wide, its columns from its
  right edge, and the columns past it are left out). When some are left out, the Properties
  say "Some of the text does not fit in the box" and a red plus shows at the box's corner (Encore's overset text);
  make the box taller or the text shorter
- The fourth alignment button, **≡** (**Justify last left**), spreads every line of a paragraph text but the last of
  each paragraph from one side of its box to the other: Japanese gets the room between every two characters, a line
  of words without Japanese at its spaces. The last line, and a text without a box, start at the left. A vertical
  text's columns are spread down to the box's height in the same way (the last column starts at the top)
- **Window ▸ Styles** (Ctrl+F2) puts a predefined look on text: choose a set (**General**, built in, or **User**,
  your own), select a text object or buttons in the Menu Viewer, and press **Apply** (or double-click the style). A
  style is a font, size, color, character formatting and drop shadow; on a button it changes the formatting and the
  shadow of its text (the size, color and font of button text are the menu's). **New** keeps the look of the
  selected text or button as a style of the User set, **Delete** removes one. The **Image** / **Text** / **Shape**
  buttons choose which styles are listed, as in Encore. An image or shape style is layer effects and a drop shadow
  (DiscCraft's own: **No Effects**, **White Edge**, **Dark Edge**, **Soft Glow**, **Raised**, **Raised with Shadow**,
  **Gold**, **Inner Light**); it goes on the selected image or shape, and **New** keeps those of the selected one
- **Layer effects** of an image or a shape: **Layer Effects…** in its properties (the effects it has are named
  beside it) turns on and sets a **Stroke** (a line round its outside), an **Outer Glow** and an **Inner Glow** (a
  soft light round it, or along its edges inside), a **Bevel** (raised edges, lit from the angle given) and a
  **Color Overlay**, with a live preview in the menu viewer. They are drawn into the menu on the disc and in a
  written PSD as the layer looks. A text object has the same **Layer Effects…** in its properties, and a button's
  text on the button's **Character** tab; the effects go with the text when it becomes a button (**Convert to
  Button**) and back
- **Object ▸ Create Subpicture** (Alt+Ctrl+B) gives the selected buttons a subpicture of their own (shown as **(=1)
  Subpicture** in the Layers panel), drawn in color 1 of the color set instead of their text or frame highlight.
  A button of a menu made from a PSD takes the shape of its artwork (what the button's `(+)` layer set shows),
  found by its place, or by its name when it was moved or resized since, and stretched over the button as it is
  now. Any other button (made in DiscCraft, or one without artwork) takes the shape of its own text and video
  thumbnail, as Encore makes a `(=1)` layer of a text button; a button with neither is left as it is. When the menu
  is opened in PhotoCraft (**Edit Menu in PhotoCraft**), the subpicture is in the PSD as a hidden `(=1)` layer of the
  button's set, as Encore keeps it
- **Edit ▸ Paste as Subpicture** (Shift+Ctrl+V) works on any button: select an image or shape layer and **Copy** (or
  **Cut**) it, select one button, then paste. The layer's shape becomes color 1 of the button's subpicture (shown
  as **(=1) Subpicture** in the Layers panel), added to what it had; the button is then highlighted in that shape
  instead of its text or frame. The layer's color and opacity do not matter, only its shape. A layer that reaches
  past the button widens the button to take it in, as in Encore (its text and video thumbnail stay where they were;
  the part outside the frame is left out); the highlight and the remote use the wider button. A turned button
  widens the same way, turned with it. Taking the subpicture away fits the button to its content again

Button properties:

| Field | Contents |
|---|---|
| Link | Where to go when it is pressed |
| Override | Where to go after the link's target has finished |
| Type | Normal / Chapter / Next / Previous |
| Auto Activate | The button under the cursor is activated without Enter |
| Audio / Subtitle | The audio and subtitle this button switches to |
| Routing | Where the arrow keys move (automatic / manual) |
| Transition | A video played when the button is pressed, before where it links to (on the disc a title of its own, with the video's own sound) |

**View ▸ Show Button Routing** (Ctrl+7) shows the cross of routes. The routing defaults (movement up, down, left and
right, how to wrap, whether to leave out "Next" and "Previous" buttons) and the syncing of button names are set in
[Preferences ▸ Menus](#15-preferences) (kept in the project). To lay the routes out yourself, turn off
**Automatically Route Buttons** and drag the arrows: [routing and numbering by hand](#143-routing-and-numbering-by-hand).

### 8.3 Text and shapes

- Click with the **Text tool** (T) or the **Vertical Text tool** (Y) and type. Font, font style, size, leading,
  tracking, baseline, superscript / subscript, color and anti-aliasing can be set. **Leading** is Encore's:
  **Automatic** sets the lines 120 % of the size apart; a number (typed, or picked from the **▾** list of 6 to 72) is
  the distance between the lines' baselines (between the columns of a vertical text) in pixels
- **Formatting some of the characters**: select characters in the text's **Text** field in the Properties, and the
  character rows there and in the Character panel (F3) show and set theirs alone — size, color, font, font style,
  bold, italic, underline, strikethrough, caps, tracking and baseline — as Encore's Character panel does for
  characters selected with the text tool. A **Characters** row says which ones are selected; **Whole text** lets go of
  them, and a setting then applies to every character. The alignment, leading and the other paragraph settings are
  always the whole text's. A larger size makes its line taller, and a paragraph text wraps by the characters as
  they are set (in vertical text, a column by its characters' lengths). Typed characters take the formatting of the
  character before them
- Put **Images** and **Shapes** (rectangle / rounded rectangle / ellipse) from the **Library** on the menu with
  **Place**, or by dragging them from the Library into the menu viewer: a button lands centered where it is dropped,
  an image or a shape with its corner there (moved in to stay in the frame), and a background becomes the menu's.
  The **Layers** panel handles their order and the eye / lock (the background cannot be moved)
- **Text items** (Encore's): select a text object in the menu viewer and press **Add Item** in the Library: it is
  kept in the **User** set with its text, look and box, named by its first line, and shown under **Text Items**.
  **Place** puts a copy where the text was; dragging it into the menu viewer puts its top left corner where it is
  dropped
- **Layer sets** and **replacement layers** (Encore's Library kinds, shown by their own toggles): a layer set is a
  few image and shape layers placed together (DiscCraft's own: **Title Band**, **Bottom Band**, **Thin Frame**,
  **Side Panel**), a replacement layer a placeholder that a still dropped on it replaces (**Photo 4:3**, **Photo
  16:9**, **Round Photo**; shown as **(!)** in the Layers panel). **Place** puts them where they are drawn (in the
  middle of an HD frame), dragging them puts their top left corner where they are dropped (kept in the frame), in
  one step. To keep your own: select an image or shape in the menu viewer and press **Add Item** (a replacement
  layer is kept as one, anything else as a layer set), or choose **Add the Menu's Layers as a Layer Set** in the
  Library's panel menu (**≡**) for all of the open menu's image and shape layers. An image keeps its file, so another project finds it, or
  imports it when it has none
- **Sets of your own**: the Library's panel menu (**≡**) has **New Set…** (a name; it is then shown, and
  **Add Item** puts items in it), **Delete Set** (its items move to the **User** set, so none are lost) and
  **Rename Set…**. The sets are kept in `library.json` with the items
- **File items**: **Add Items from Files…** in the panel menu (Encore's Add Item…) adds PSD, PSB and .pcraft files and
  pictures (PNG, JPEG, BMP, GIF, TIFF) to the set shown (the files are copied into `items/` in the library's
  folder). As in Encore, a file's contents tell what it is: a PSD with button sets (`(+)`) and other layers is a
  menu, a PSD of one button set only is a button, a PSD of one group only is a layer set, a PSD of one `(!)` layer
  only is a replacement layer, and any other PSD or picture is a picture (the size and the name do not count). A
  menu makes menus with **New Menu** and **Replace**, as **File ▸ Import ▸ Menu…** does (`(#)` pages included),
  and a picture is placed as an image layer. A button is placed as the PSD's picture with a button over its set,
  the set's `(=1)` to `(=3)` layers being the button's highlight (as in Encore). A layer set is placed as its
  layers, each an image layer where it is in the set (a replacement layer as one replacement layer). Each keeps the
  PSD's size (a PSD larger than the frame is shrunk into it) and goes where it is dropped, else in the middle.
  The file is copied into `<project>.menus/` when it is used, so the project's menus and pictures stay when the
  item is deleted from the Library
- **Import Folder…** (DiscCraft's own): makes a set named after the folder chosen, and after each folder under it
  that has PSDs or pictures, and adds their files (to a set of that name if there is one). Many files are copied
  in the background, the status bar showing how far it is. A folder of menu and button PSDs you collected becomes
  a library this way
- **Object ▸ Drop Shadow…** (Shift+Ctrl+O), **Flip Horizontal / Flip Vertical** (Alt+Ctrl+H /
  Alt+Ctrl+V), **Rotate ▸** (180°, 90° clockwise / counter-clockwise). Any angle with the Rotate tool (R)
- **Guides**: **View ▸ New Guide…** (Shift+Alt+Ctrl+:) sets one at a position you type; **Show Guides** (Ctrl+:),
  **Snap to Guides** (Shift+Ctrl+:), **Lock Guides** (Alt+Ctrl+:) and **Clear Guides** handle them

### 8.4 Colors and highlights

**Menu ▸ Edit Menu Color Set…** sets the normal / selected / activated colors
(highlight frames, text and subpictures). **Highlight groups** let several buttons light up together.
Type a **Name** and press **New** to keep the set in the project; it is then listed under **Color Set** for any
menu, and **Delete** removes the chosen one (menus that took it keep their colors). **Export…** writes the set
to a file (`.dcmenucolors`) and **Import…** reads one into the dialog, for another menu or project.
**View ▸ Show Normal Subpicture / Show Selected Subpicture / Show Activated Subpicture** (Ctrl+3 / Ctrl+4 / Ctrl+5) compare them on the canvas.
For choosing the groups button by button, and for invisible highlights, see
[highlight colors, button by button](#145-highlight-colors-button-by-button).

### 8.5 Background and motion menus

Set in the menu's sheet of the Properties panel (**Basic / Motion / Pop-up**).

- The background is a color / an image / a video asset (not a timeline). With video it becomes a motion menu. The Motion tab's Video and Audio can also be filled by dragging the circle on the left of the field (the pick whip) onto an asset in the Project panel (an asset of the right kind is marked gold; over anything else the line turns red). A button's transition Asset and the Basic tab's Background (a picture or a video) work the same way
- Given a video, a menu made from a PSD keeps its PSD, as in Encore: the video takes the place of the PSD's bottom
  layer (its background), and the other layers (buttons, texts, decorations) stay over the video. Setting the
  Motion tab's video back to **None** brings the PSD's background back. Editing in PhotoCraft and saving to a file
  use the PSD as it is, and the video stays when it is read again. On a menu with pages, the video goes under every
  page with the same background (Encore's pages are one menu with one background)
- Loop count and loop point, duration (a menu is at most 254 seconds)
- **End Action** (where to go when time runs out; Menu ▸ Set End Action… opens it too) and **Override**
- The **Pop-up** sheet makes it a pop-up menu (with all its pages) and sets its background timeline / background frame (Blu-ray)

**Menu ▸ Create EffectCraft Composition…** makes an EffectCraft project from the menu's layers; the rendered movie
can be the menu's background (a motion menu). [Motion menus, with sound and movement](#146-motion-menus-with-sound-and-movement)
is the whole job, including the loop, the audio and what to hide afterwards.

### 8.6 Reworking in a PSD

- **Edit ▸ Edit Menu in PhotoCraft** (Shift+Ctrl+M): turns the menu into a layered PSD and opens it in PhotoCraft
  (or the default application); a menu made from a PSD, with no text, shape or button text added and no button
  moved, opens that PSD as it is. It is read
  again automatically when you save. The PSD is kept in `<project>.menus/`. When it is read again, each `(+)`
  group finds its button by name (a renamed group by its layer id, which Photoshop keeps; in a PSD without layer
  ids, a renamed group that overlaps its button; a copied group is a new button) and the buttons take the PSD's
  stacking order: a button found keeps its link and settings (the default button and the links to it follow it),
  new groups add buttons and the buttons of groups that are gone are removed. A menu made from a PSD with `(#)`
  pages reads every page again
- **Menu ▸ Save Menu as File…**: writes the menu as a PSD
- In the PSD (both commands above), the texts and the buttons' texts are editable type layers, as Encore writes
  them: in Photoshop they can be retyped with the Type tool and keep their font, size, color, alignment, paragraph
  box and angle, and a drop shadow is a layer style. Until a text is retyped, the layer shows the text as DiscCraft
  draws it (Photoshop lays text over the picture with its text gamma, so the soft edges look a little brighter). A
  text with other layer effects (stroke, glow, bevel, overlay) is written as pixels
- A menu made from a PSD, or edited in PhotoCraft or another image editor, keeps its PSD's own layers in both
  commands' PSD (they are not flattened into one picture): what was added in DiscCraft since goes over them, a
  button's new text into its `(+)` set, and a new button as a new set. On a menu with `(#)` pages, the additions go
  into the page's group. When the PSD is not the size of the disc's frame (a 1920x1080 PSD in a PAL DVD project,
  for example), it is written at its own size with its layers, and what was added in DiscCraft is scaled to it. A
  button moved or resized in DiscCraft takes its `(+)` set's layers to its place and size in the PSD (its video
  frame too, when that was moved on its own), so it stays there when the PSD is read again. A button turned or mirrored
  in DiscCraft has its set turned or mirrored in the PSD too (read again, the turn is in the PSD's layers and the button's
  own turn goes back to none)
- A menu with pages is written whole into one PSD, from whichever page: the first page at the top level, the later
  pages as the groups `(#) ページ 1`, `(#) ページ 2`… (each with its buttons' sets). When it is read again, each page
  follows its own group, and a `(#)` group added in the editor becomes a new page. The texts and shapes of a menu
  with pages are not written into the PSD and stay in DiscCraft (in the PSD, the top level's art shows on every page,
  and the art in a `(#)` group other than its buttons is not shown, as in Encore)
- **Menu ▸ Replace Menu…**: replaces the open menu with a PSD's design, keeping the links by button number
- **Menu ▸ Save Menu as Template…** (Ctrl+Alt+M): saves it in the Library's **User** set

### 8.7 User operations

**Menu ▸ Set Menu User Operations…** and **File ▸ Set Disc User Operations…** decide what the remote control may
and may not do during playback (25 user operations on a DVD, the UO mask on a Blu-ray).

## 9. Building the navigation

### 9.1 First Play and the Title button

**First Play** is what runs first when the disc is put in; the **Title Button** is where the Title button goes.
They are set automatically when the first timeline or menu is made. To change First Play, right-click an item in
the Project panel or the Flowchart and choose **Set as First Play** (the Title Button is set in the properties). In
the Flowchart, you can also drag the disc onto the item's box.

### 9.2 Flowchart

**Window ▸ Flowchart** (F5). It is laid out and drawn as Encore's: a tree that grows from the disc to the right.

- The disc is on the left. Its **First Play** goes to the first item, and each item's links go to the column right
  of it, in the order of its buttons. **Every link leads to a box of its own**: a link to an item already shown
  (a second button to the same timeline, a title that goes back to its menu) leads to a faint copy of it, so no
  line turns back. Each box is placed so its link comes in level with the button or end action it leaves from, or
  below the box before it when there is no room
- A box is the item's picture (a timeline's first chapter's poster frame, a chapter playlist's first entry's, a
  playlist's first item's), in an edge of its kind's color, with the mark of its kind at the top left and, at the
  top right, **where its link goes in**: **C** the chapter (the picture is that chapter's frame), **B** the button a menu is entered at (its default
  button when the link names none), **A** /
  **S** the audio track and subtitle the link selects. A menu lists its buttons under it page by page
  (**Page 0**, **Page 1**…). A button shows its text, or its name when it has no text (the buttons of a menu taken
  from a Blu-ray are named after what they play)
- The arrow of a link is two thirds along it. Click a box to select it, or a button's row to select the button (its
  row darkens and its link turns blue); double-click to open it in its viewer, a menu with the button its link
  enters at selected
- As in Encore, clicking a button's row lines its link's box up with the row (the boxes before it move up, the ones
  after it down), and clicking a box lines its link's row up with it; what you clicked stays where it is. The
  boxes stay that way until you click another
- Items the disc never reaches (nothing links to them, or only the Title button) are in the **tray** at the bottom,
  each kind by name.
  Drag one onto a timeline, slideshow or playlist to make it that item's end action, or onto the disc to make it the
  First Play
- The slider between the flowchart and the tray zooms out from 100 % (where the flowchart opens) to 10 %; the
  small and large marks at its ends zoom out and in by 10 % a click. Boxes moved by hand shrink and grow with the
  rest; the tray keeps its size
- With the **Move tool** boxes can be dragged. **Auto Layout** / **Auto Layout All** put them back
- With the other tools, drag a box onto another box: the dragged item's end action becomes that item (a menu dragged
  onto a timeline becomes the timeline's end action; onto the disc, the First Play). The disc dropped on a box makes
  that item the First Play. A timeline dropped on a menu's button row ends at that button (the disc dropped there
  starts the disc at that button). The box pressed is selected (the Properties panel shows it) and stays where it is,
  a line runs from the right end of its name to the pointer (gold where a drop links, red over a box it does not
  link to), and its name shows beside the pointer. After the drop the box pressed stays put on the screen, and the new link's target lines up level with
  where the link leaves. A tray item dropped on an empty place is put there, with its own links (its
  **Auto Layout** puts it back in the tray). Once something links to it, it takes its place in the tree beside that
  link
- Drag from a button's row or the right end of a box's name to a menu, timeline, slideshow or playlist (or a faint
  copy of one) to link them (the box a drop would link turns gold); a pick whip from the Properties panel can be
  dropped on a box too
- The right-click menu has Open / Specify Link / Rename / Set as First Play and more
- Hovering a box shows its whole name, and where its end action goes when no line shows it (Stop, Last Menu)
- **View ▸ Show All Thumbnails** puts pictures in the boxes; without them the boxes are just their names (the tray
  keeps its pictures, as in Encore). The flowchart's right-click menu has it too, with **Auto Layout All**,
  **New**, **Import** and **Preview**

For reading a whole disc off the page — First Play, menus that lead back up, what nothing links to — see
[the Flowchart as a map of the disc](#148-the-flowchart-as-a-map-of-the-disc).

### 9.3 Kinds of links

| Place | What it decides |
|---|---|
| Button | Link (where pressing goes), override (where to go after the target), routing (arrow key movement) |
| Timeline | End action, override, remote menu |
| Menu | End action (when time runs out), override, duration |
| Disc | Override (the disc's default destination) |

## 10. Subtitles

### 10.1 Importing

- **Timeline ▸ Import Subtitles ▸ Text Script…** (SRT / WebVTT / text with timecodes; UTF-8 / UTF-16 /
  Shift_JIS; ASS / SSA, SCC, MCC, EBU STL, TTML / DFXP and SAMI files can be chosen too) adds one subtitle track to the selected timeline
- **Timeline ▸ Import Subtitles ▸ FAB Image Script… / Image Script…** read subtitles that are pictures (JPG,
  GIF, PNG, TIF or BMP), as Encore does. A FAB image script has one line per picture
  (`file start end left top right bottom`) and asks for the folder of its pictures; an image script starts with
  `Display_Area (left top right bottom)` and `Directory <folder>`, then `number start end file`. In **Map
  Colors**, click the first picture to pick its **Background** (transparent), **Fill / Color 1** (drawn in the
  color group's fill) and **Outline / Color 2** (the group's stroke); any other color is transparent, so pictures
  with sharp edges and three colors look best. **Relative** moves every subtitle by the timecode given (`-` in
  front for earlier). Picture subtitles show their file name on the timeline and cannot have their text edited;
  they can be moved and trimmed like other subtitles
- Or import a subtitle file as an asset and drop it on the Timeline Viewer to make the clips
- **Subtitles in the video** (an MKV's subtitle tracks, an MP4 / MOV's text subtitles and VobSub): a timeline made of such a video
  gets its subtitles as subtitle
  tracks (up to 32). Text subtitles (SRT, WebVTT, ASS / SSA, MP4 / MOV text (tx3g)) are taken out as `.srt`, a Blu-ray's PGS as `.sup`
  and a DVD's subtitles (VobSub) as `.idx` and `.sub`,
  into a `<project name>.subtitles` folder beside the project (a temporary folder before the project is saved), and
  become ordinary subtitle assets (editable too). ASS styling (placement and color tags, drawings) is dropped and the
  text kept. Each track takes the language the file names. A VobSub without a palette (such as an MKV made from a VOB alone) is taken out with a default palette that shows white letters with a black edge. In a Blu-ray project each VobSub picture becomes a PGS subtitle (its colors and transparency as they are, enlarged to the Blu-ray's frame). In a DVD project, PGS pictures are turned into the DVD's
  four subtitle colors (transparent and three colors chosen from the whole track; white letters with a black edge
  become white, black and the gray between). Forced subtitles (shown even with subtitles turned off) stay forced either way. To add them later: **Timeline ▸ Import Subtitles ▸ Subtitles in the Video** (DiscCraft's own)
- Text scripts written by Encore (UTF-16 LE) can be read too. **Timeline ▸ Export Subtitles ▸
  Subtitle Track** writes SRT / text scripts
- **Create Subtitle** of a slideshow makes subtitles from the slides' names and descriptions

### 10.2 Editing

On a subtitle track of the Timeline Viewer, drag a clip's edge to trim it and double-click to change the text
(Enter / Shift+Enter for a new line, Esc to finish). The shortest trim is 0.4 seconds (13 frames NTSC, 11 PAL).

The subtitle buttons of the Monitor work too (**Previous Subtitle / Next Subtitle / Trim Subtitle In-Point to
Here / Trim Subtitle Out-Point to Here / Add Subtitle**). **Add Subtitle** puts a clip of 2 seconds at the playhead
(it needs 2 free seconds before the next subtitle).

In the timeline, drag a subtitle clip to move it along its track, or drag its left or right edge to trim it. It
moves by whole frames, stops at the clips beside it and at the start, and stays at least 13 frames long (a clip
already shorter keeps its length); an outline shows where it goes, and Ctrl+Z puts it back. With **Snap subtitle
clips** (Preferences ▸ Timelines; off by default, as in Encore) the moved edge snaps to the edges of the subtitle
clips, the chapter points and the playhead near it. A press on a chapter point's line still drags the chapter.

### 10.3 Appearance

Select a subtitle clip and the Properties panel shows the **Subtitle Clip** sheet.

| Field | Contents |
|---|---|
| Text / Duration / In point / Out point | The text and the times |
| Highlight | Group 1 to 3 (a set of colors). **Track Setting** follows the track's group |
| Stroke | None / Thin / Medium / Thick / Extra Thick |
| Align | The vertical place (100 % is the bottom) |
| Justify | Left / Center / Right (center by default; left and right stand on the title-safe edges) |

The colors are set under **Color Set** in the properties of the timeline (for slide subtitles, of the slideshow).

- Each of groups 1 to 3 has a color and an opacity for the fill, the stroke and the anti-alias. The default
  colors are Encore's
- With **Create anti-alias color from fill and stroke** on, the anti-alias color (the one that softens the edge of
  the letters) is halfway between the fill and the stroke. Turn it off to choose your own
- Type a **Name** and press **New** to save the current colors as a color set of the project. Saved sets can be
  chosen in the **Color Set** list and removed with **Delete** (a timeline holds a copy of the colors, so changing
  a set later does not change it)
- **Export… / Import…** exchange a color set as a file (`.dccolors`). **Reset to Default** brings back the original
  colors

Keep subtitle text inside the title-safe area (80 % of the frame). **View ▸ Show Safe Areas** (Ctrl+6) shows it.
Subtitles that do not fit are reported by the [project check](#11-checking-the-project).

## 11. Checking the project

**File ▸ Check Project…** (Shift+Ctrl+L), the **Check Project** button on the right of the **Build** panel,
or F4. In the check window, tick the items under **Check** and press **Start**; the results come out by item in two
columns, **Name** and **Problem** (an item with several problems is folded into "{n} errors"; the wording follows
Encore). An error has a cross in a circle and a warning an exclamation mark in a triangle before it, so they can be
told apart without the colors; the colors themselves are chosen to stay apart for every kind of color vision. The
Build panel's check list, its result and the layer break check (a tick for a good place) mark their lines the same way.

| Category | What it looks at |
|---|---|
| Button Links | Buttons whose target is missing or whose link is not set, buttons outside the frame, a default button that does not exist, buttons the arrow keys cannot reach from the button a menu opens on, menus whose links lead only to other menus |
| First play | Whether First Play is set |
| Orphans | Timelines and menus no item leads to |
| End actions | Items whose end action is not set |
| Title Button | Whether the Title Button is a menu |
| Playlists | Empty playlists and slideshows, chapter playlists without entries, slides with a bad duration |
| Overrides | The override settings |
| Remote Menus | Whether the remote menu is a menu |
| Overlapping Buttons | Buttons whose highlights overlap, menus with too many buttons |
| Menu Total Size | Menus without buttons, durations, a mix of 4:3 and 16:9 |
| Disc capacity | Whether the disc is over its size, whether the bit rate is too low |
| Chapters and Trims | More than 99 chapters, the first chapter not at the start, chapters out of order |
| Timeline Bitrate Too High | On a DVD, timelines whose video (used as it is) and audio tracks together are over 9.8 Mbps |
| Subtitle Text Overflow | Subtitles whose text does not fit the title-safe frame (11 lines or more at the standard NTSC size, or a long line that cannot be broken). The subtitle track and the in / out times are shown |
| Subtitle Spacing | On a Blu-ray (HD or PAL), subtitles less than 5 frames after the one before on the same track. Not looked at for a DVD |
| Playback Type | On a DVD, a chapter playlist set to **Random** or **Shuffle** with more than 64 entries: a DVD picks from the first 64 only. (Encore plays random and shuffle chapter playlists in order on a DVD; DiscCraft writes them as set) |
| Track and title limits | 8 audio tracks, 32 subtitle tracks, 99 DVD titles and so on |
| Media files | Media that is offline, missing or of a kind that cannot be used |
| Other | Anything that fits none of the above |

The **Build** button always runs the check before building; when there are problems a dialog offers
**Show** (open the check window) / **Ignore and Continue** / **Cancel**.

## 12. Previewing

### 12.1 Project Preview (preview without building)

**File ▸ Preview** (Alt+Ctrl+Space), or the play button of the toolbar. Without building, a window opens that plays
the project as it is with DiscCraft's own VM. The window's size follows the disc's picture and the zoom; it cannot be
resized or maximized by hand. At 100% the picture is 480 lines high for a DVD (576 for PAL) in its 4:3 or 16:9 shape,
and 1920 × 1080 for an HD Blu-ray; the window holds it exactly. When that does not fit the display, it shrinks until
it does.

- The control bar below has the zoom (**100%** or **50%**; choosing one resizes the window), the audio and subtitle
  tracks, the current item (name, button or chapter
  number, still / motion or the playing time), **Title** / **Menu** (**Pop-up Menu** on a Blu-ray), the arrow keys
  and Enter, previous chapter / stop / pause / play / next chapter, **Run the End Action**, **Go to Chapter**
- **Exit Here** (open the item being watched and exit) and **Exit and Return** (go back to where you were). Closing
  the window with × is the same
- Titles play with picture and sound, and go on to their end action when they finish. The arrow keys and Enter
  are the remote control; Space pauses
- A chapter playlist plays its entries one after another (each chapter of its timeline up to the next chapter
  point), and a slideshow shows its slides for their durations with its audio clips. The chapter number follows
  what is on screen, so previous / next chapter go on from there. A slide set to advance manually stays up until
  next chapter (or Enter); while it waits its sound stops too, as on the disc, and next chapter goes on from where
  it stopped. A slide moves with its pan and zoom as on the disc, Scale and Crop fills the frame,
  and the transitions between slides (cross dissolve, dip to black, wipe) run across each cut as the build makes
  them. With the subtitle stream on, a slide with **Create Subtitle** shows its name (and description) as the
  disc does. A chapter playlist set to **Shuffle** plays every entry once in a random order, and one set to
  **Random** a random entry each time (up to 99 here), as a player does
- A motion menu that has been rendered (**File ▸ Render ▸ Motion Menu**) plays as on the disc — the background's
  video and the motion buttons, looping from its loop point. Before that, or after a change to the project, it
  shows the menu as it stands (the background's first frame), as Encore does. An HD Blu-ray's motion menus play
  here too, once rendered (or once the disc has been built with the same cache)
- A video already transcoded by a build or Transcode Now (a DVD's MPEG-2, an HD Blu-ray's H.264) is played, so the
  preview shows the disc's quality. One not transcoded yet is made from the source, and the screen says which it shows
- On an interlaced disc (DVD, SD Blu-ray, 1080i) each field is shown on its own, 59.94 / 50 a second
- The screen icon at the left end of the control bar chooses **In This Window** or **Full Screen on Display n**. Full
  screen, the disc's picture fills the chosen display (keeping its shape), and this window shrinks to the control bar
  and stays in front of it. The arrow keys and Enter also work on the full-screen side, and Esc comes back

### 12.2 Monitor (playing the build result)

**Window ▸ Monitor** (F9). **Open Build Output** in the Monitor reads the `VIDEO_TS` / `BDMV` of the written folder
and plays it. An ISO image or a DDP image is read in place, without taking its files out. The remote control's arrow keys, Title / Menu, chapters and audio / subtitle work.
A Blu-ray's playlist shows its items in turn, each as its own title (a timeline, a slideshow or a chapter playlist).
The remote's chapter keys go through a timeline's chapters and on from its last chapter to the next item.
Before building, it shows the picture and sound of the selected timeline as they are (Space to play, with sound;
subtitles appear in the colors of the color set).
DTS tracks are silent.

## 13. Building

**Window ▸ Build** (F2), or **File ▸ Build ▸ Folder…** / **Image…**.

| Field | Contents |
|---|---|
| Format / Output | DVD / Blu-ray, a **Disc** (written to the disc in a recorder), a folder (`VIDEO_TS` / `BDMV`), an ISO image, or for a DVD a **DDP Image** (for replication) |
| Build | Starts the build. It saves the project and checks it first |
| Source | The current project, or with the output **DVD Disc** / **Blu-ray Disc** a **Disc image** made before (its file in the box under the list, or **Browse…**) |
| Destination | When empty, the place shown in faint text (`<project name>_DVD` / `_BD` beside the project; `<project name>.iso` for an image; `<project name>_DDP` for a DDP image). For a folder or a DDP image, naming an existing folder makes a `<disc name>` folder inside it (a place that already has `VIDEO_TS` / `BDMV`, or a DDP image's `DDPID`, is built again in place). An image cannot be given a folder. A relative path such as "discs" (one that does not start with a drive or /) is made inside the folder of the faint-text place |
| Disc Info | The usage bar (**Refresh Usage** calculates it), the disc's name (also the ISO's volume label), the size (**Custom**, last in the list, takes a size of your own in GiB beside it — 1 GiB = 1,073,741,824 bytes — from 0.001 GiB up to a single-layer DVD's 4.7 GB (4.38 GiB), or a BDXL's 128 GB (119.21 GiB) on a Blu-ray; a larger DVD is DVD9. The usage bar and the project check then measure against it. Sizes are shown in binary units, MiB and GiB (1 MiB = 1,048,576 bytes), as on the command line; the disc kinds' names, 4.7 GB and the others, are their makers' sizes in billions of bytes. The used part counts what multiplexing adds to the video and sound (about 2 %), shown orange in the bar and as its own part of the line, as the DVD-ROM content is green (hold the pointer over the line for all the parts). With a manual layer break on a DVD9, two more lines show each layer — layer 0 up to the break, which holds at most 2,086,912 sectors (4,076 MiB), and layer 1, which holds no more than layer 0 — and the room left on each; the project check warns when a layer would be too full), **DVD-ROM content** / **BD-ROM content** (**Browse…** chooses a folder; its files and folders go in the disc's root, beside `VIDEO_TS` / `BDMV`: a manual or photos to read on a computer. A folder build copies them, an image holds them. They take that much of the capacity from the video, and the line under the bar shows their size. **Clear** takes them off. A file must be under 4 GB, folders at most 7 deep) |
| Layer Break | DVD-9 only. Automatic / manual. Manual is set by timeline and position (timecode / frame / seconds, **Playhead**) |
| Region Codes | DVD only. All regions / custom (ticks for 1 to 8). **Parental level**: none, or 1 to 8 (8 is the most restricted). A player whose parental level is set lower asks for its password before the disc plays (at the start, and when a title is started from the remote) and stops when it is not given; a player with no level set plays as usual. A timeline, slideshow or chapter playlist can ask a level of its own (**Parental level** in its properties: the disc's, none, or 1 to 8), and a timeline can name what plays in its place when the level is not raised (**If Not Allowed**: another title or a menu; not set, the player stops). A timeline's chapter can have another video for players below a level (the DVD standard's parental block: **Parental Alternative** and **For Levels Below** (2 to 8) in the chapter's properties; the command is `timeline.setParentalChapter`): the title then becomes a version for each range of levels, which the player chooses by its own level (it asks no password; the other video goes on the disc with its own sound; the Project Preview plays the version for the player's parental level in Preferences ▸ Preview, the other video in its chapter, while the Monitor shows the timeline itself). The same levels are written for every country, and this has not been tried on a hardware player |
| Parental Control | Blu-ray only. **Parental level**: none, or 1 to 8. A Blu-ray player sets its parental control as an age, so each level is given one (1 all ages, 2 six, 3 ten, 4 thirteen, 5 fifteen, 6 seventeen, 7 eighteen, 8 twenty-one). A player below that age does not start the disc (it asks no password). The levels of timelines, slideshows and chapter playlists work the same way, and a timeline below its level plays its **If Not Allowed** link (not set: the player stops); links to a chapter of that title are checked too. A chapter's **Parental Alternative** works too: the title becomes versions by age (playlists of its chapters with the alternative video in place), chosen by the player's age (a link to a chapter plays that chapter of the version). A playlist plays its items' titles in turn, as on a DVD, so each item asks its level and plays its version for the player's age. A built Blu-ray in the Project Preview plays as a player whose age is the parental level in Preferences ▸ Preview, and shows the version for that age (with the alternative video). Not tried on a hardware player |
| Project Check | The check results (the same rows as the check window) |
| Result | Errors, the number of titles / chapters / the size, **Simulate** (runs the VM through the built DVD folder or image) |

During a build the **Build Progress** dialog sits in the middle of the window, as in Encore, and the rest of the
window cannot be used until the build ends (keys and dropped files included). It shows one bar for each thing the
build is doing, as the clips are transcoded side by side, and the time taken (the status bar and the Progress panel
show the progress too). **Cancel** stops the build at its next picture; what is already transcoded stays for the
next build. The window can still be minimized: on Windows its taskbar button shows a moving bar while the build
runs, red when it failed, and lights up when the build ends while the window is not in front. A build that fails
says why in a dialog (**Copy** puts the error on the clipboard); the error also stays under Result.

- Converted media stays in `<project name>.cache` beside the project file (a folder each for DVD and Blu-ray; the next
  build skips the conversion, and folder and ISO builds use the same media). The output gets only the disc, and the
  `disccraft-cache` an earlier build left there is removed. A project not saved yet keeps it in `disccraft-cache` at
  the output and moves it beside the project file when it is first saved. **Save As** under another name or in another
  folder takes the cache along (not to another drive: the next build converts again). When a build goes through, what it did not use (conversions made before a setting changed, conversions
  of media taken out of the project) is removed from there. `--cache` on the command line keeps it elsewhere to share
  it (nothing is removed from a shared cache)
- An ISO is UDF + ISO 9660. On Windows a double click in Explorer mounts it. The disc folder is built beside it
  (`<name>.files`), made into the image and removed once the image is written (it would be as large as the ISO; for a
  project not saved yet, the converted media in `disccraft-cache` stays there). The Monitor plays a built image by reading inside it
- A DVD-9 image with a layer break leaves a note in `<name>.layerbreak.txt` at the same place. The image puts the
  break at the start of a 16-sector block, as a dual-layer disc needs: when the break's cell starts elsewhere, its
  title set is moved a few sectors later in the image (the VIDEO_TS folder build is not moved). The project keeps
  the layer break of the last DVD-9 image built from it, too, and saves it with the project (with the image's path
  relative to the project file): the Build panel's Layer Break group shows it when the project is opened again,
  and writing that image to a dual-layer disc takes it, even without the note
- A **DDP Image** (DVD only, as in Encore) is what a replication plant takes in place of a master disc: a folder
  holding `MAIN.DAT` (the disc image), `CONTROL.DAT` (the disc's control data: its size and layout) and `DDPID`
  (which says what the two files are and where they go on the disc). These are the same files Encore CS6 writes
  for the same image. The `VIDEO_TS` folder is built beside it (`<name>.files`) and removed once the image is written. A dual-layer (DVD-9) disc's DDP
  image has a folder for each layer, as Encore writes it: `Layer 1` (layer 0's part of the image, `CONTROL.DAT`,
  `DDPID`) and `Layer 2` (the rest of the image and its own `DDPID`)
- With the output set to **DVD Disc** / **Blu-ray Disc**, the destination becomes **Recorder** (the drives that
  can write; **Refresh** looks again), **Write Speed** (the speeds the disc in it takes; **Maximum** is the
  fastest), **Copies** (1 to 99) and **Auto-erase rewritable discs** (a DVD-RW and the like is erased first, a
  DVD+RW or BD-RE written over, erased first when it holds data and Windows can erase it; off, only a blank disc is written) and **Verify the disc after writing** (on at
  first; DiscCraft's own: the disc is read back and compared with the image sector by sector before it comes out),
  with the kind of disc in the recorder and its free space under them. **Build** makes an image beside the project,
  writes it to the disc, closes the disc, verifies it and opens the tray. A disc that differs from the image is
  reported with the first sector that differs. From the second copy on, insert a blank disc and press **Write**. When a disc could not be
  written, **Try Again** writes the same image again. The image is removed at the end or on **Cancel**. While
  writing, the Build Progress dialog shows what is being done (writing, closing or verifying the disc), the time
  taken, the time left at the pace so far, and **Stop** (a write-once disc stopped part way cannot be used); the
  taskbar button shows how much is written or verified, and the window does not close. Windows' disc writing (IMAPI2) does the writing; a computer without a recorder
  shows "Not found". Encore's **Run test before writing** is not available, as IMAPI2 has no test write. On the
  command line, `disccraft-cli recorders` lists the recorders and their discs, and `disccraft-cli burn <image>`
  (`--recorder E:`, `--speed 8`, `--erase`, `--no-verify`) writes an image and verifies it, and
  `disccraft-cli verify <image>` (`--recorder E:`) compares a disc already written with its image. macOS and Linux
  cannot write discs yet
- A DVD-9 image goes on a blank **DVD+R DL** with its layer break: before writing, the drive is told to end the
  first layer where the image's layer break is (the `<name>.layerbreak.txt` beside the image), and after writing,
  where the disc's layers really meet is checked. Without that, the drive would change layers wherever its first
  layer is full, mostly not at the start of a cell. A disc whose first layer is fixed elsewhere (a DVD-R DL, or a
  DVD+R DL whose layers were set before) is not written, and a disc whose layers meet elsewhere after writing is
  reported. `disccraft-cli recorders` shows a dual-layer disc's first layer (its sectors, and whether it can still
  be set). DiscCraft writes a DVD+R DL with its own commands to the drive rather than Windows' writing (which set
  the disc's first layer to half the image on its own): it holds the drive, sets the first layer, asks the write
  speed, writes the image (waiting while the drive's buffer is full, and when the drive does not answer, going on
  from where it says the next write goes), flushes the drive's buffer, closes the track and finalizes the disc for
  DVD players, then gives the drive back its own speeds (the speed asked for writing holds for reading too:
  without that, the disc was verified no faster than it was written, and on the inner part of a layer at half of
  that). Each step, with its time, the speed reached and what the drive answered, goes into
  `<name>.burnlog.txt` beside the image, with the drive's name and the disc's media ID (its maker's code, such as
  `MKM-003-00`), what the drive says while it is busy, and, when a write fails, what the drive says of it. A DVD+R
  DL a writing stopped on calls itself blank, but its first layer stays fixed: DiscCraft does not write it again
  (part of it may be written), and the Build panel's disc line says so
- With the source **Disc image** (as Encore's), **Build** writes that image as it is: the project is neither built
  nor checked, and the image stays afterwards. An image checked before (or one already burned once) goes on the
  disc unchanged. A DVD-9 image is written with the layer break of its `<name>.layerbreak.txt`; one larger than a
  layer without that note is not written to a dual-layer disc (the drive would change layers anywhere)
- **File ▸ Create Disc Label…** (DiscCraft's own; Encore has none) makes the label to print on a printable disc on
  the printer's disc tray, as a DesignCraft document, and opens it in DesignCraft. Its page is the disc, 120 mm
  square. Choose the printable ring as the disc's package says ("wide printable" from 22 mm across, others from
  43 mm, to 118 mm), the menu whose background fills the ring (none: nothing is printed but the text), the disc's
  name and whether its named chapters are listed. On the page's first layer, named after the disc's face: the ring
  as one path of two circles (the inner one a hole), the picture placed in it (nothing is printed on the hole or
  past the edge; it can be moved or replaced inside the ring), the disc's name across the upper half and the
  chapters in the lower half (whole entries a line, at the largest size that fits), as type in points in the font
  DiscCraft sets menus in, sharp at any printer's resolution. Over it, a layer of guides that does not print (the
  disc's edge, the printable ring, the hole), locked: the face's layer is the one in use when the document opens,
  so a logo or a track list pasted in prints (place it inside the ring; it is not cut by it). The title is the
  disc's name (empty without one; type it in the dialog). `<project name> Disc Label.designcraft` is written beside
  the project.
  The label is linked to the project and kept when the project is saved (with its path relative to the project
  file, so a project moved or copied together with it still finds it): **File ▸ Open Disc Label** opens it again in
  DesignCraft (a PSD in PhotoCraft). The top of the dialog shows the project's label: **Open**, **Link a File…** (a
  label made elsewhere), **Unlink** (the file stays where it is). A label made beside the project before labels were
  linked is offered there (**Link This File**). Making another label links the new one instead; the earlier file
  stays.
  Print it with DesignCraft's **File ▸ Print**: the printer's CD/DVD paper, at 100 % (not scaled to fit), centered,
  with the printer's disc settings (inner and outer diameter) as the package says too. Without DesignCraft, the
  label is a PSD for PhotoCraft (300 or 600 dpi, the ring as a layer mask on the group of the picture and the
  texts, the guides a hidden layer), opened in PhotoCraft. On the command line: `disccraft-cli disc-label
  <project> --out <name>.designcraft` (made by DesignCraft's command line, `designcraft-cli`; `--out <name>.psd`
  for the PSD; `--inner 43`, `--outer 118`, `--menu <menu name>` or `--menu none`, `--title <title>`, `--no-chapters`,
  `--dpi 600` for a PSD, `--link` to link it to the project and save the project)
- How much of the disc is left, and what to do when it is not enough:
  [reading the disc's size as you work](#149-reading-the-discs-size-as-you-work)

## 14. Advanced techniques

The chapters before this one go in the order the work does. This chapter is the part that makes a disc
feel authored: scene-selection menus with pictures in the buttons, menus built out of the Library, routes
you set by hand, hidden buttons, highlight colors chosen button by button, motion menus with sound, and
reading the disc's size as you work. Each section is steps you can follow, with the limits next to them.

### 14.1 A scene-selection menu with pictures

Chapter points mark where scenes start. Link them to buttons and the viewer can jump to a scene instead of
scrubbing for it, and can step through the video with the remote control's Next and Previous Chapter buttons.

1. **File ▸ Import ▸ Timeline…** (Shift+Ctrl+T) makes an asset and a timeline for every video you choose,
   so the timelines do not have to be made one at a time. The first video becomes **First Play**.
2. Double-click a timeline in the Project panel to open it in the Timeline Viewer, and make sure the
   Monitor is showing (**Window ▸ Monitor**, F9).
3. Move the playhead to an obvious scene change and press **Timeline ▸ Add Chapter Point** (the `*` on the
   numeric keypad). Points are numbered in order and renumber themselves when one is added between two
   others.
4. Name the point in its properties. A chapter's name is normally the name of the button that will lead to
   it; **View ▸ Show Chapter Names** (Ctrl+8) puts the names on the timeline where you can read them.
5. Work through the video. **Add Chapter Points at Interval…** is for a video whose scenes are even
   (5 minutes by default).
6. Give the button a better picture than the scene's first frame. Move the playhead to a frame that stands
   for the scene and choose **Timeline ▸ Set Poster Frame**, or type a timecode into **Poster Frame**
   in the chapter's properties. The poster frame gets a flag of its own with the chapter's number; drag it
   to move it, and empty the field to go back to the chapter's own frame.
7. Make the menu: **Menu ▸ Create Chapter Index** for a button per chapter, or the Library's
   **Thumbnail Grid** preset for a menu of picture buttons. A button linked to a chapter shows that
   chapter's poster frame, or the chapter's own frame when it has none.

Things to know:

- Chapter 1 is always the first frame of the timeline. It cannot be moved or removed, and a new timeline
  comes with one. When the video starts black (a fade-in), its poster frame is set, as Encore sets it, to the
  first half second that shows something (1.5 s for a fade of a second or so)
- For MPEG-2 that goes on the disc as it is, a chapter point can only land on a GOP start. Drop the point
  where you want it and DiscCraft moves it to the nearest free GOP start, so a point in the middle of a
  GOP will not stay exactly where you left it. Trims snap the same way.
- A still thumbnail with no poster frame shows the chapter's first bright (non-black) frame, so a scene
  that opens on a fade-in from black still shows something in the button.
- A DVD takes 99 chapters in a title. A page of a chapter index holds 18 chapter buttons, or 6 when the
  index is made as multiple pages.
- With **Motion Buttons** on, a thumbnail button plays its video instead of holding one picture, from the
  linked chapter's start or its poster frame.

![The Timeline Viewer with chapter points](manual/images/en/timelines/timeline.png)

### 14.2 Building a menu out of the Library

The Library holds DiscCraft's own menu, button, image, background and shape presets, and the ones you save
into it. A menu made this way is an ordinary menu afterwards; nothing marks where it came from.

1. In the **Library** panel, click the kind toggle for menus (the first picture) and choose the set
   (**General**, or **User** for your own), select a preset and press **New Menu** (the picture button with
   a **+** under the list). It opens in the Menu Viewer and appears in the Project
   and Menus panels.
2. Name it (**Alt+Ctrl+R**) — "Menu #1", "Scene Selection", whatever you will recognize next month.
3. Click the kind toggle for buttons (the second picture), select one and press **Place** (the arrow
   going into a frame) once for every timeline the menu is to offer. The
   buttons land on the canvas.
4. With the **Selection tool** (V), move them roughly where they belong. Select several (Shift-click, or
   drag around them) and use **Object ▸ Distribute** and **Object ▸ Align** to space and line them up.
   With **Align Relative to Safe Area** on, the safe area frame is the reference instead of the canvas.
5. For a title in the same look as the buttons: select a button, **Ctrl+C** and **Ctrl+V**, then
   **Object ▸ Convert to Object**. The button goes and its text stays where it was, at the same size in
   the same face. Retype it with the **Text tool** (T). Copy and paste between menus the same way to carry
   the look along.
6. Select the title and choose **Object ▸ Drop Shadow…** (Shift+Ctrl+O). Tick **Drop Shadow** and
   **Preview**, set color, opacity, angle, distance, size and spread, and press **OK**. The same dialog
   works on a button, an image or a shape.
7. For a way back, paste the text again, change it to "Main Menu" and press **Ctrl+B**
   (**Object ▸ Convert to Button**). This is how a button is made out of nothing.
8. Link each button ([14.7](#147-five-ways-to-link-a-button)), and set the menu's **End Action** and
   **Default Button**.
9. When a menu is worth keeping, **Menu ▸ Save Menu as Template…** (Ctrl+Alt+M) puts it in the Library's
   **User** set, and it is there in the next project too.

A background can be changed at any time: select a background in the Library and press **Place** or
**Set Background**. **Replace** swaps the open menu's design for another preset's and keeps the links by
button number.

![The Library panel](manual/images/en/screen/library.png)

### 14.3 Routing and numbering by hand

Routing is the path the highlight follows when the viewer presses the arrow keys. DiscCraft works out a
sensible path for you (the rules are in [Preferences ▸ Menus](#15-preferences) and are kept in the
project, so the disc routes the same wherever it is built). Set it by hand when the buttons are arranged
oddly, when a row should not wrap, or when a route should lead somewhere nobody would think to look.

The automatic routing follows Adobe Encore CS6's rules. Buttons whose left (top) edges or centers line up
within 9 px form a column (row): up and down (left and right) walk along it and wrap at the ends. A button
just out of line (overlapping the row but 10 to 18 px off) breaks the whole row, and so do buttons that partly
overlap each other and a button 10 to 18 px from one of the row's (a bar just below it). A bar that contains other buttons (a strip behind a row of items) is in no row and steps
into the buttons inside it. Without a row or column, an arrow goes to the nearest button that way (up and down
only within about 68° of straight on, or less than 400 px to the side), or else to one beside it: one level with it
first, the nearest by the gap between them, the clockwise one on a tie (up goes right, down left). When "Next" and "Previous" buttons are left
out, the leftmost button goes up and left to "Previous" and the rightmost down and right to "Next".

1. Click the menu's background — not a button or text — so the Properties panel shows the menu's sheet,
   and turn off **Automatically Route Buttons** on the **Basic** tab.
2. **View ▸ Show Button Routing** (Ctrl+7) draws a cross on every button: the number in the middle is the
   button's number, and the number on each arrow is the button that arrow key moves to (0 is nowhere).
3. Set the numbers first. **Number** in the button's sheet moves the button in the list, and the arrows
   point at numbers, so numbering left to right and top to bottom makes the rest of the job obvious. The
   menu's **Offset** is where the remote control's number keys start counting.
4. Drag an arrow of the cross onto the button it should lead to (that button is framed in gold). Releasing it
   over empty canvas clears that route. The directions you have not touched stay automatic.
5. Turn the routing display off and try it: **File ▸ Preview** (Alt+Ctrl+Space) and the arrow keys.

![The button routing cross](manual/images/en/advanced/routing.png)

### 14.4 A hidden button and an Easter egg

An Easter egg is an asset nobody finds by accident. On a disc it is reached through a button that is not
drawn — or not drawn until the highlight lands on it — and through a route nobody walks by default. There
are two kinds, and they differ only in which highlight is visible:

- one that shows its highlight when the cursor arrives, so a careful viewer can find it,
- one whose highlight is invisible too, so the only way to know you have found it is to press Enter.

Make one like this:

1. Make a menu (**File ▸ New ▸ Menu**, Ctrl+M, or a Library preset) and place two or three ordinary
   buttons and one image (**Library ▸ Images ▸ Place**). Do not overlap them.
2. Select the image and press **Ctrl+B**. That is the hidden button. Give it its link now — a timeline, a
   playlist, a slideshow — because a button with no link is reported by the check.
3. Click the background and turn off **Automatically Route Buttons**, so the route is yours to lay out.
4. In the **Layers** panel, open the button sets of the two buttons that are only there to be walked
   through and switch their eyes off. Their text and picture disappear; they stay buttons, and their
   highlights and links still work.
5. Select those two buttons and set **Highlight** to **Group 2**. Leave the visible button and the image
   button on **Group 1**.
6. **Menu ▸ Edit Menu Color Set…**, choose **Menu Default**, tick **Preview**, and set every opacity in
   Highlight Group 2 to 0 % — colors 1, 2 and 3, in both the selected and the activated column. The group 2
   buttons vanish completely.
7. In the same dialog, give Highlight Group 1 a color you will notice (bright green is the classic) —
   that is the sign that the viewer has arrived. If the egg should stay dark even when it is found, set
   its opacity to 0 as well and the button is invisible even when selected.
8. Turn the routing display on and number the buttons: the visible one 1, the invisible ones 2 and 3, the
   hidden one last. Then drag the arrows so that the only way to the hidden button is a silly path —
   left, up, left — and every wrong key sends the viewer back to button 1.
9. Preview it with the arrow keys, not the mouse.

Notes:

- A hidden button is still a button. It holds its space, its highlight must not overlap another's, and it
  counts towards the 36 buttons of a menu.
- Keep it inside the frame. A button outside the frame is reported by the check and cannot be reached.
- An invisible button with no link is an error you will never see on the screen; run
  **File ▸ Check Project…** (Shift+Ctrl+L) before you build.
- To have the egg give the viewer their way back, link it to a timeline whose **End Action** is
  **Last menu**, or set the end action to the menu they came from.
- The other trick worth knowing: a button can link to a menu **with a button chosen**, so the menu opens
  with that button already highlighted.

### 14.5 Highlight colors, button by button

A menu's highlights are subpictures: overlay pictures drawn on or around a button when the cursor arrives
(selected) and when the button is pressed (activated). A menu has a color set — a normal group and three
highlight groups, and each group has three colors, each with a selected and an activated color and
opacity. Every button says which group it uses.

1. Select the menu and choose **Menu Default** in **Color Set** instead of **Automatic**. Automatic
   invents colors for each menu, which is fine when there is one menu and messy when there are six.
2. **View ▸ Show Normal Subpicture / Show Selected Subpicture / Show Activated Subpicture**
   (Ctrl+3 / Ctrl+4 / Ctrl+5) shows each state on every button of the canvas (the same again hides it).
3. Select a button (click inside its border, off the routing cross) and change **Highlight** to another
   group. Buttons in the same group are highlighted together, which is what makes a row of "Chapter 1 / 2 / 3"
   buttons read as one group.
4. **Menu ▸ Edit Menu Color Set…** is where the colors are. Tick **Preview** and move the dialog aside so
   some buttons are still visible: change a color or an opacity and the menu changes with it. **Use
   Selected Colors as Activated Colors** makes pressing a button look like arriving at it.
5. Most discs use one color scheme throughout. Change Menu Default once and every menu that uses it
   follows.

To carry colors into another project, save the menu as a template (Ctrl+Alt+M) and open that template
there; a menu's color set has no file of its own. Subtitle color sets do (`.dccolors`,
[10.3](#103-appearance)).

![The Menu Color Set dialog](manual/images/en/advanced/color-set.png)

### 14.6 Motion menus, with sound and movement

A menu becomes a motion menu the moment its background is video. There are three ways to get one, in
order of how much trouble they are.

**A video behind an ordinary menu**

1. Import the video as an asset (**File ▸ Import ▸ Asset…**, Ctrl+I). It is the video, not a timeline,
   that goes behind a menu.
2. Select the menu, open the **Motion** tab of its sheet, and choose the video in **Background**. The
   first frame appears behind the buttons; the buttons and the graphics stay as they were. On a menu made from
   a PSD, the video takes the place of the PSD's bottom layer, and the other layers stay over it.
3. Set **Loop** (how many seconds of the video the menu uses), **Loop #** (**None** for once only, a
   number, or **Infinite**) and, if the loop should not start at the beginning, **Loop Point**.
4. Set **Duration** (a menu is at most 254 seconds) and the **End Action** for when the time runs out.
   Without an end action a motion menu loops; a still menu with no end action stops on its last picture.
5. **Audio** is what plays while the menu is up. A still menu repeats with the length of its audio.

**Movement made in EffectCraft**

**Menu ▸ Create EffectCraft Composition…** writes the menu out as a layered PSD, makes an EffectCraft
project from it at the disc's frame rate and pixel shape, and puts a render of the menu's movie in the
render queue. Animate the layers there — a title that slides in, a background that breathes — and render.
When the movie appears, DiscCraft reads it and sets it as the menu's background automatically. Then:

- hide the layers you animated in the **Layers** panel, so on the disc they start empty and arrive with
  the movie instead of being drawn twice,
- set **Loop #** to **None**, so the movie plays when the menu opens and stops on its last frame instead
  of starting again,
- watch it in the Project Preview after **File ▸ Render ▸ Motion Menu**, or after building (**Window ▸
  Monitor**, F9, **Open Build Output**). Until it is rendered, and in the Menu Viewer always, a motion menu
  shows the background's first frame — the same as Encore.

**Movement in the buttons**

**Motion Buttons** on the **Motion** tab makes the menu's thumbnail buttons play their video. It costs bit
rate, and it is the kind of motion menu that older players mind most, so try it on a real player before a run
of discs. After **File ▸ Render ▸ Motion Menu** the Project Preview plays the buttons' video; a button linked to a
slideshow shows its first slide, still, as in Encore.

### 14.7 Five ways to link a button

| Way | How | Use it when |
|---|---|---|
| Drag and drop | Drag a timeline, slideshow, playlist or chapter playlist from the Project panel onto the canvas. It becomes a button there, named after the item and linked to it. Drop a chapter marker from the Timeline panel onto a button in the Menu Viewer to link the button to that chapter (out of the timeline the marker stays put and carries the link) | You are making the menu and the item or chapter is to hand |
| The **Link** field | Select the button and choose the target in its sheet. A button's list has the timelines' chapters as well as the timelines. The list is grouped under a heading for each kind and opens with the current target in view. With many targets a filter box appears at the top: type to narrow the list, and Enter takes the first target (↓ moves into the list, where the arrow keys and Enter also choose; Esc closes). The ▶ on the right has Cut / Copy / Paste / Delete and a submenu for each menu and timeline (the current target is shown selected), **Link Back to Here** (back to the field's own item: a button's own menu with that button, a timeline from its start), Return to Last Menu, **Resume** (a menu's buttons and end action only: from a menu brought up with the remote's Menu button during a title, back to where the title was; on a Blu-ray pop-up menu it closes the menu and playback goes on) and Stop | You are setting several buttons in order |
| The pick whip | Drag the circle at the left of the field onto the item in the Project panel or the Flowchart, a chapter marker or a menu's button | The target is far down a long list |
| **Object ▸ Specify Link…** (Ctrl+L) | A dialog with every target grouped by kind. For buttons it also sets the audio and subtitle the button switches to | You want the whole project in one list, streams included |
| The Flowchart | Drag from a button's port to another node, or right-click a node ▸ **Specify Link…** | You are drawing the navigation and want to see where it goes |

The same five ways set an end action, an override and a remote menu. Two targets are worth remembering:
**Stop** ends playback, and **Last menu** goes back to the menu the viewer came from — that is what makes
"Play All" behave.

### 14.8 The Flowchart as a map of the disc

The Flowchart (**Window ▸ Flowchart**, F5) is where the navigation can be read instead of hunted for. The
disc is on the left; the menus, timelines, slideshows and playlists its **First Play** leads to grow from it to
the right as a tree of boxes, each link a line into a box of its own.

- Drag a box out of the **tray** at the bottom onto the disc to make it the first thing the disc does, or onto a
  timeline to make it what plays after that timeline.
- Drag from a button's row to a menu, timeline, slideshow or playlist to link it. Drag from the right end of
  a title's name to say where it goes when it finishes. A link back to an item already in the tree goes to a
  faint copy of it, so a menu that leads back up to a higher menu reads as a loop rather than a tangle, and
  each copy says which chapter or button the link goes in at. What is in the tray is an orphan.
- **Auto Layout** / **Auto Layout All** tidy the boxes; a box you have moved by hand stays where you put
  it until you ask for **Auto Layout** on it.
- Right-click a node for **Open**, **Specify Link…**, **Rename…**, **Set as First Play**, and
  **Preview from Here** (the preview starts at that item).
- **View ▸ Show All Thumbnails** puts a picture in every box, which is the fastest way to find the menu
  you meant.

A disc that plays badly is usually one with a missing end action or an orphan. The check finds both
([11](#11-checking-the-project)), and the Flowchart shows them as boxes with no line into them.

![The Flowchart with linked menus and timelines](manual/images/en/navigation/flowchart.png)

### 14.9 Reading the disc's size as you work

Bit budgeting is deciding how much picture quality fits on the disc. The disc's size is fixed; the video's
bit rate is what gives.

- The **Build** panel's **Disc Info** bar is the running total (**Refresh Usage** recalculates it). Small
  projects need nothing more than a glance at it now and then.
- A DVD holds everything at once: video, audio, subtitles and the menus' own video. The ceiling is
  9.8 Mbps for a title, and the check reports a timeline that passes it (**Timeline Bitrate Too High**)
  when the video is used as it is.
- When the video is converted, DiscCraft chooses the bit rate to fill the disc, up to 9.8 Mbps by default.
  Longer content means a lower rate, and a lower rate shows first in fast motion and in film grain.
- If the disc is over, the choices are the same three they always were: cut content, lower the rate, or
  use a bigger disc (DVD9, BD50…). DVD-9 adds the layer break, which is best placed at a scene change —
  set it by timeline and timecode under **Layer Break** ([13](#13-building)).
- Keep the audio honest too. Converted audio is AC-3 192 kbps (448 kbps for 5.1); AC-3, WAV and DTS go on as they are, so a
  1.5 Mbps WAV track or a 1.5 Mbps DTS track is 1.5 Mbps taken off the video.
- A rough figure for a DVD5: about an hour at the top rate, and two hours at a rate most people will not
  complain about. Two hours of busy action on one disc is where the quality starts to suffer.

### 14.10 Blu-ray

The same project can be built as a Blu-ray. **File ▸ Project Settings…** or the **Disc** panel switches the
authoring mode, and the **Disc** panel also chooses the video's size, SD (MPEG-2) or HD (H.264).

- Blu-ray is HDMV only (no BD-J), and the menus work as they do on a DVD.
- A **pop-up menu** is a Blu-ray menu shown over the video while it plays: make it on the menu's **Pop-up** tab,
  and choose it as **Pop-up Menu** in the Properties of the timeline it should pop up over (only menus set as
  pop-ups are listed; a pop-up menu that no timeline chooses does not appear on the disc, and the project check
  warns about it; one chosen as **Remote Menu** by an earlier version still pops up). The pop-up appears wherever
  the title is played from (a chapter, after a pop-up button jumps to a chapter, a resumed title). The viewer can call it up in the middle of a title. It shows what the
  menu draws over the video — texts, pictures and the buttons as you designed them — without the menu's
  background. A pop-up menu made from a PSD shows, as in Encore, its button sets and those of its `(#)` pages only;
  the other layers outside them (a white Background, say) do not show. The menu viewer, too, shows only what the
  disc shows, over transparency (a checkerboard) unless a background timeline is set. A pop-up menu with pages (**Menu ▸ Add New Page**) pops up with all of them, on its first page: a
  button to another of its pages turns the page while the title plays on (up to 254 pages of up to 254 buttons;
  otherwise such a button leaves the title for that page's menu, as before)
- HD (1080p, 720p) is H.264, and clips are joined at IDR pictures, so trims come out exactly where you
  cut them (on a DVD a converted clip is too; MPEG-2 that goes on the disc as it is is cut at a GOP start).
- To give the disc a video's frame rate, choose an HD format in the **Disc** panel, then right-click the video
  asset in **Project** and choose **Same as Source Frame Rate**: the disc takes the format at that size with the
  video's frame rate (one **Edit ▸ Undo** takes it back). At 1080 lines a 29.97 or 25 frames/s video takes
  1080i59.94 or 1080i50, the Blu-ray formats at those rates, which carry its progressive frames as two fields each;
  a rate no format has at that size (50 or 59.94 at 1080 lines, 30) is refused, and so is a video whose pictures
  are not evenly timed (MPEG-2 with soft pulldown). A variable-frame-rate file is taken at the rate it declares,
  so use a fixed-rate video as the reference. The clips themselves are imported and transcoded as before.
- Below **Blu-ray codec** the **Disc** panel of an HD Blu-ray has two check boxes, both off at first. **Keep source
  video** stops the build when a title's clip cannot go on as it is at its exact source frame rate, instead of
  converting it (a transcode setting chosen for the asset is still used; menus and the video that fills gaps between
  clips are not covered). **Reject audio truncation** stops the build when sound that starts at or after the end of a
  title's video would be left off (when it is off, a title is as long as its video, and that sound does not go on).
  A project switched to SD with either on shows **Turn off the active HD-only options to build in SD.** Turn it off
  with its check box before building.
- A DTS file goes on a Blu-ray as it is (its core), as on a DVD.
- To copy an existing Dolby TrueHD track (including Atmos and the accompanying AC-3) or DTS-HD Master Audio
  track without decoding it, import the original `BDMV/STREAM/*.m2ts` file as an asset, and use
  `timeline.addBluRayLosslessTrack` with the asset, timeline and source PID (a decimal number). Keep the original
  `BDMV/CLIPINF/*.clpi` beside the stream folder. This is a whole-track Blu-ray export option. The source must
  already carry its disc-format audio, and the track cannot be trimmed, moved or joined. The build stops if any
  encoded unit of such a track starts at or after the end of the video. The author's video and menu use the disc
  project's normal settings. The monitor may not decode the included HD audio.
- Subtitles on an HD or PAL Blu-ray need 5 frames between one subtitle and the next on the same track; the
  check reports it (**Subtitle Spacing**).
- Build it the same way (**File ▸ Build ▸ Folder… / Image…**); the folder is `BDMV` instead of `VIDEO_TS`.
  The Project Preview and the Monitor play a built Blu-ray, pop-up menu included.

### 14.11 What is not here yet

So that you are not looking for it:

| Encore has | DiscCraft |
|---|---|
| Burning to a disc on macOS and Linux | Not there (Windows writes to a recorder's disc). DiscCraft writes a folder, an ISO, or a DVD's DDP image |
| Copy protection (CSS, AACS) | Not there. Only the region code flags |
| BD-J menus | Not there. Blu-ray is HDMV |
| GOP headers as marks on the ruler, and Alt-stepping between them | Not there. On MPEG-2 that goes on the disc as it is, chapter points and trims snap to GOP starts automatically (converted video is cut on any frame) |

## 15. Preferences

**Edit ▸ Preferences…** (Ctrl+K). Categories on the left, settings on the right.

| Category | Contents |
|---|---|
| General | The default television standard (for new projects). **Playback quality** (as in Encore: High, Draft, Automatic): how large the Monitor plays a title's pictures — High at the disc's frame size, Draft at half, Automatic (the default) at half only for HD larger than 1280 × 720, so 1080-line titles play smoothly. Kept in `config.toml` |
| Audio/Video Output | **Audio output device**: the system's default, or one of the output devices, for playback in the Monitor and the previews (from the next time playback starts; a device that is no longer there gives way to the default). **Video output**: Off, **A window of its own**, or (on Windows) one of the connected displays — the picture of the title the Monitor or a preview plays is then also shown there, full screen on that display or in a window you can put anywhere; Esc in that window turns it off. Full screen on a display of its own, the picture stays above the other windows and that display's taskbar while you work in DiscCraft's window (not when DiscCraft's window is on the same display). Menus are not sent out, only titles' pictures. **Disable video output when in the background** (on by default) takes the output window away while no DiscCraft window is in front. Kept in `config.toml` |
| Timelines | Still duration (the slide duration of new slideshows; 6 seconds by default), Subtitle duration (the length of a subtitle added in the Monitor; 2 seconds by default), Audio language / Subtitle language (the language of new tracks; empty uses the disc's audio language), Snap subtitle clips (off by default). Kept in `config.toml` |
| Preview | The player the Project Preview and the Monitor stand for. **TV mode**: 16:9 Widescreen, 4:3 Letterbox (a 16:9 title is shown with bars above and below, on a 4:3 screen), or 4:3 Pan & Scan (the middle of a 16:9 title fills the 4:3 screen, its sides cut). **Player region code**: All regions, or one of 1 to 8 — a DVD limited to other regions does not open in the preview (the status bar says why). **Audio language**: when the disc chooses no audio track itself, a title's first track in this language is heard. **Subtitle language**: when no subtitles are shown, a title's first subtitle track in this language is shown. A built Blu-ray opened in the preview picks its first audio and subtitle streams in these languages too, as a player does, while the disc has chosen none. **Player parental level**: None, or 1 to 8 — a disc whose parental level (Build panel) is higher does not play, as on a locked player (the preview has no password to give). The defaults (widescreen, all regions, no language, no level) play every disc as it is. **Preview playback quality**: the same choice for the Project Preview's titles (High by default). Kept in `config.toml` |
| Media | Where DiscCraft keeps its **Library Content** (your own library items) and its **Media Cache Database** (the lengths, sizes and thumbnails remembered of media files, and the indexes of MKV files and of transport streams (`.m2ts` / `.ts` / `.mpg` / `.vob`), so a large file opens at once in a later session instead of being read through again), each with **Browse…** (put it in another folder), **Default** (back beside the settings) and **Show in Explorer**. A library folder that already holds a library is opened as it is; an empty one gets the items you have now. A new cache folder is used from then on, and the old one is left as it is. **Clean** empties the media cache: the files are read again when next needed (a build's transcodes, kept beside a saved project in `<project name>.cache` or at the build's destination for a project not saved yet, are not touched). Nothing is ever written into or beside your media files |
| Menus | Button routing (movement up, down, left and right, how and by which rule to wrap, leaving out "Next" and "Previous" buttons), the default for syncing button names. **Kept in the project** (the routing is the same whichever computer builds it) |
| Memory | **Installed RAM**, and **Transcodes at a time**: Automatic (one for every processor core), or a number. A build and Transcode Now convert several titles at once and each takes memory of its own, so choose fewer to leave more for other applications. **Use the hardware encoder for HD H.264** (Windows; it can be chosen only when a graphics card's encoder is found; off by default): a Blu-ray's 1080p and 720p H.264 is encoded on the hardware instead of the processor. In one pass (VBR or CBR) as it is; in two passes as one pass and, when its size came out more than 2 % off the target, once more with the average corrected, so that it fits the size (about four to six times as fast as two passes on the processor, at a picture as good or better). A video already at the disc's size and colors goes to the encoder as it was decoded, with nothing converted. On an NVIDIA card, progressive H.264 and HEVC video (10-bit too) in an MP4 / MOV / MKV file or a transport stream (`.m2ts` / `.ts` / `.mts`), in BT.709 or in HDR (HLG, PQ) and BT.2020 (its colors converted as the processor converts them), is decoded and encoded inside the card (4K 10-bit HEVC goes from 20 frames a second to about 400), also at another frame rate, with black bars for another shape, turned upright as its file says (as a phone's often is), and as fields on a 1080i disc. An interlaced source goes inside the card too when the disc is interlaced at its height and frame rate (1080i): its fields stay apart, scaled across only. 1080i is encoded on the hardware only on an NVIDIA graphics card that can encode fields (the Blackwell generation, such as the RTX 50 series). Standard definition, and a video the encoder cannot open or fails on, are converted on the processor. From the CLI, the environment variable `DISCCRAFT_HARDWARE_ENCODER=1`. **Hardware encoding** (**Best Quality** / **Balanced** / **Fastest**; Balanced by default): how the hardware encoder weighs speed against quality. Balanced is about 1.4 times as fast as Best Quality with nearly the same picture (from the CLI, `DISCCRAFT_HARDWARE_SPEED=quality` / `balanced` / `speed`). **Use the graphics card to scale and convert pictures** (off by default): pictures that cannot go to the encoder as they are are scaled and converted on the card. Faster mainly when a small source is enlarged to HD (from the CLI, `DISCCRAFT_GPU_CONVERSION=1`). Kept in `config.toml` |
| Interface | Display language (日本語 / English). On macOS the app menu's **Language** switches it too. Until you choose one, every start follows the operating system's display language (Japanese on a Japanese system; English on an English system and on one in any other language). **Appearance**: **System** (follows the OS's dark or light), **Dark** (the default) or **Light**. **Dark Theme** / **Light Theme**: the theme for each appearance (**DiscCraft (Encore)**, the default, DiscCraft's colors after Encore's; the built-in themes the other Craft apps have; or a theme in the Craft theme library). They change at once and are kept for the next start. The appearance and the themes are shared with the other Craft apps |

## 16. Keyboard shortcuts

`Ctrl` is `Cmd` on macOS. Some (Ctrl+Z and others) do not act while you type text (Ctrl+Z then takes back typing in the field; once Enter applies the field, the field lets go of the keyboard and Ctrl+Z undoes the change. After Tab moves to the next field, Ctrl+Z / Shift+Ctrl+Z are Undo / Redo as long as nothing is typed there).

### 16.1 Files and projects

| Key | Operation |
|---|---|
| Ctrl+N / Ctrl+O / Ctrl+S / Shift+Ctrl+S | New project / Open / Save / Save As |
| Shift+Ctrl+W | Close Project |
| Ctrl+I | Import ▸ Asset… |
| Shift+Ctrl+I / Shift+Ctrl+K / Shift+Ctrl+U | Import ▸ Menu… / Pop-up Menu… / Menu Page… |
| Shift+Ctrl+T / Shift+Ctrl+G | Import ▸ Timeline… / Slideshow… |
| Shift+Ctrl+L | Check Project… |
| Alt+Ctrl+Space | Preview |
| Ctrl+Q | Exit |

### 16.2 Creating and editing

| Key | Operation |
|---|---|
| Ctrl+M / Ctrl+T / Ctrl+G | New Menu / New Timeline / New Slideshow |
| Ctrl+Z / Shift+Ctrl+Z | Undo / Redo |
| Ctrl+X / Ctrl+C / Ctrl+V / Ctrl+D | Cut / Copy / Paste / Duplicate |
| Delete | Clear |
| Ctrl+A / Shift+Ctrl+A | Select All / Deselect All |
| Alt+Ctrl+R | Rename… |
| Ctrl+E | Edit Original |
| Ctrl+W | Close (what the viewer of the selected menu, timeline, slideshow or chapter playlist shows; the one opened there before it is shown, if any; the item stays) |
| Shift+Delete | Ripple Delete (the video clip under the playhead of the Timeline Viewer goes; the rest moves up) |
| Alt+Shift+Ctrl+R / Alt+Shift+Ctrl+H | Replace Asset… / Locate Asset… (the asset selected in the Project panel) |
| Shift+keypad * | Set Poster Frame (the chapter the playhead is in; the keypad's * alone, and the main keys' *, add a chapter point) |
| Alt+Ctrl+T | Move Track to View (the timeline scrolls to the audio track that is heard) |
| Shift+Ctrl+F | Save Frame as File… (the frame at the playhead of the Timeline Viewer, as a PNG in square pixels) |
| Shift+Ctrl+M | Edit Menu in PhotoCraft |
| Ctrl+K | Preferences… |

### 16.3 Objects

| Key | Operation |
|---|---|
| Ctrl+B | Convert to Button |
| Ctrl+L | Specify Link… |
| Shift+Ctrl+O | Drop Shadow… |
| Alt+Ctrl+H / Alt+Ctrl+V | Flip Horizontal / Flip Vertical |
| Ctrl+] / Shift+Ctrl+] | Bring Forward / Bring to Front |
| Ctrl+[ / Shift+Ctrl+[ | Send Backward / Send to Back |
| Ctrl+Alt+M | Save Menu as Template… |
| V / A / M / R / T / Y / Z | Selection / Direct Select / Move / Rotate / Text / Vertical Text / Zoom tool |

### 16.4 View and playback

| Key | Operation |
|---|---|
| Space | Play / stop |
| L / J / K | Play faster (from stopped: at normal speed) / play slower (from stopped: at 0.5×) / stop |
| + / - / \\ | Zoom In / Zoom Out / Fit in Window |
| ← / → | One frame back / forward |
| Home / End | To the start / end of the timeline |
| `*` (numeric keypad) | Add Chapter Point |
| Ctrl+3 / Ctrl+4 / Ctrl+5 | Show the normal / selected / activated subpicture highlight |
| Ctrl+6 / Ctrl+7 / Ctrl+8 | Show Safe Areas / Button Routing / Chapter Names |
| Ctrl+: / Shift+Ctrl+: / Alt+Ctrl+: | Show Guides / Snap to Guides / Lock Guides |
| Shift+Alt+Ctrl+: | New Guide… |

### 16.5 Window

| Key | Operation |
|---|---|
| F1 | DiscCraft Help… (this manual) |
| F2 / F3 / F4 / F5 | Build / Character / Check Project / Flowchart |
| F6 / F7 / F8 / F9 / F10 | Layers / Library / Menus / Monitor / Progress |
| F11 / F12 / Ctrl+F2 / Ctrl+F3 | Project / Properties / Styles / Timelines |
| Ctrl+F4 | Tools: show or hide the toolbar under the menu bar (kept for the next start) |

## 17. Command line and scripts

Everything the GUI does can also be done from `disccraft-cli` (building, inspecting a project, running scripts).

```
cargo run -p disccraft-cli -- commands [--json]
cargo run -p disccraft-cli -- exec <project.dcproj> <command> [params-json]
cargo run -p disccraft-cli -- run <project.dcproj> <script.jsonl>
cargo run -p disccraft-cli -- inspect <project.dcproj> [--json]
cargo run -p disccraft-cli -- build <project.dcproj> --out <dir>
cargo run -p disccraft-cli -- build <project.dcproj> --iso <file> [--cache <dir>] [--audio-language ja]
cargo run -p disccraft-cli -- build <project.dcproj> --ddp <dir>
cargo run -p disccraft-cli -- bd-chapters <D: | disc folder | .mpls> [--playlist 1 | --all] [--json | --ogm]
cargo run -p disccraft-cli -- check-disc <disc folder | .iso | DDP folder> [--json]
cargo run -p disccraft-cli -- disc-info [--recorder E:]
```

- `commands` lists the engine's commands (id, label, place in the menus, shortcut, parameters). `--json` for JSON
- `exec` runs one command and prints the result as JSON. It saves the project when it changed
- `run` runs a JSON Lines script. One line is one command, `{"command": "...", "params": {...}}`.
  Lines starting with `#` or `//` are ignored. A script may be up to 16 MB
- `inspect` prints a summary of the project (`--json` gives the JSON of `project.inspect`)
- `build` makes a folder with `--out`, an image with `--iso` and a DVD's DDP image with `--ddp` (into that folder).
  `--cache` names where converted media is kept;
  `--audio-language` gives the language (ISO 639-1) of audio that has none
- `bd-chapters` lists a Blu-ray's playlists (length, number of chapters, clips) and prints the chapters of the
  main one, the longest, with their start times and lengths: a disc in a drive (`D:`), a disc's folder, its
  `BDMV` or `PLAYLIST` folder, or one `.mpls` file. `--playlist 2` picks another playlist, `--all` prints every
  playlist's chapters, `--json` gives all of it in seconds, and `--ogm` prints the chapters as an OGM chapter
  file (`CHAPTER01=00:00:00.000`). Handy for placing chapter points where a Blu-ray of the same video has them.
  Only the playlists are read; an encrypted disc's playlists are not encrypted, but its video cannot be used
- `check-disc` checks the structure of a built DVD-Video or Blu-ray (HDMV) disc before you play or burn it: the folder
  the disc was built into, its `VIDEO_TS` or `BDMV` folder, an image (`.iso`) or a DDP image's folder. It reads the disc
  as it was built, without the project, and lists every broken reference or bound it finds with the file and the object
  in it (`--json` as JSON). It exits with 1 when there is an error, so a script can stop there. Nothing is written
- `disc-info` prints what the drive tells of the disc in a recorder: a DVD+R's or DVD+RW's media ID, whether it is
  empty, open or finalized, its sessions, each track (its start and size, whether it is reserved or blank, where
  the next write goes, the last sector written) and a dual-layer disc's first layer (and whether a writing stopped
  on an empty DVD+R DL before). Nothing is written: for finding out what a writing that
  failed left on a disc (Windows; `recorders` and `burn` are described in [Building](#13-building))

## 18. Using it from an AI agent (MCP)

`disccraft-cli mcp` runs as an MCP server (JSON-RPC over standard input and output). It has three tools.

| Tool | Contents |
|---|---|
| `disccraft_commands` | The list of commands (id, label, menu, shortcut, parameters) |
| `disccraft_execute` | Runs one command with its parameters |
| `disccraft_inspect` | Inspects the current project and gives the check results |

It does not start without the folders its commands may read (`--automation-read-root`) and write
(`--automation-write-root`), each given once or more, and a command that names a file outside them is refused (the
manual's chapter 21 has the details). In your MCP client, register `<repository path>/target/release/disccraft-cli` as the command with
`mcp --automation-read-root <FOLDER> --automation-write-root <FOLDER>` as its arguments (connected over stdio).

With `--bridge 127.0.0.1:<PORT>` it drives the DiscCraft window started with `disccraft --control <PORT>` instead of a
project of its own (give both the same `DISCCRAFT_CONTROL_TOKEN`, 64 hexadecimal characters; a tool that takes a
picture of the window is added; the manual's 21.2 has the details).

## 19. Limits and rules

| Item | Limit |
|---|---|
| Buttons | 36 in a menu |
| Buttons of a 16:9 DVD menu, with highlights for a 4:3 television | 18 |
| Menu duration | 254 seconds |
| Video clips in a timeline | 99 |
| Chapters | 99 in a title (DVD) |
| DVD titles | 99 |
| Audio tracks | 8 |
| Subtitle tracks | 32 |
| Chapter index | 18 buttons a page (6 a page for a multi-page index) |
| Slide duration | 6 seconds by default. Transitions 0.1 to 10 seconds (2 by default) |
| Subtitle trim | 0.4 seconds at the shortest (13 frames NTSC / 11 PAL) |
| Subtitle text | Up to 10 lines at the standard NTSC size inside the title-safe frame |
| Gap between subtitles | 5 frames or more on a Blu-ray (HD / PAL); no limit on a DVD |
| DVD bit rate | 9.8 Mbps for video, audio and subtitles together |
| Sizes | DVD5 4.7 GB, DVD9 8.5 GB, BD25 / BD50 / BD100 / BD128, or a custom size |
| Drop | 500 files at a time |
| Recent projects | 10 |
| Workspaces | 32 (names up to 64 characters) |

Other rules:

- Button highlights do not overlap on the disc (they may overlap on the editing screen)
- A timeline has a video as its first clip (an empty timeline can be made, but the project check reports it as an
  error and it cannot be built)
- MPEG-2 that goes on the disc as it is is cut at GOP starts (a trim or a chapter snaps to the nearest); video that is
  converted is cut on the frame
- A 16:9 menu also uses the same 720×480 frame in SD and is shown stretched sideways (an HD Blu-ray uses a
  1920×1080 frame). The aspect ratio of a DVD's menus is the same for the whole disc
- Converted audio is Dolby Digital (AC-3) 192 kbps stereo, or 448 kbps 5.1 for sound of five to eight channels. AC-3 and WAV media are used as they are, and so is DTS
  (`.dts`). Dolby Digital Plus (E-AC-3: `.eac3`, `.ec3`, or an `.ac3` holding E-AC-3) is converted to Dolby Digital
- MPEG-2 video that fits a DVD (720 / 704 / 352 wide) is not converted. The clips of one title must have the same
  width
- MPEG-1 video (a VCD's `.mpg`, an `.m1v`) of 352x240 (NTSC) or 352x288 (PAL) whose stream says up to 1.856 Mbps goes
  on a DVD as it is, 4:3. One marked as variable bit rate is measured over the whole file: it goes on as it is when no
  second of it is above 1.856 Mbps, else it is converted. Its MPEG audio is converted to Dolby Digital.
  MPEG-1 and MPEG-2 clips are not joined in one title. On a Blu-ray MPEG-1 is converted

## 20. When something does not work

| Symptom | What to do |
|---|---|
| Media is "offline" | Right-click in the Project panel ▸ **Replace Asset…** and give the new place |
| The build stops with "there are problems" | Open **Check Project…** and read **Name** and **Problem**. When it cannot be fixed, choose **Ignore and Continue** in the dialog |
| The pop-up menu does not appear with the remote | Is it a Blu-ray project? Is **Set as Blu-ray Pop-up Menu** checked on the menu's **Pop-up** tab? Is the menu chosen as **Pop-up Menu** in the Properties of the timeline it should pop up over (**Check Project…** warns about a pop-up no timeline chooses)? A pop-up shows only while a title plays (not over a menu) |
| A menu does not play | Check First Play, the button links and the end actions in the Flowchart |
| A button does not respond | See whether highlights overlap (red frame); **View ▸ Show Button Routing** shows where the arrows lead |
| A hidden button cannot be reached | Its route has to come from a button that can be reached: [a hidden button and an Easter egg](#144-a-hidden-button-and-an-easter-egg) |
| No sound | Choose the track you hear with the speaker button in the Monitor's track header. DTS tracks are silent in the Monitor and the preview (they do go on the disc). On Linux the ALSA development package (`libasound2-dev` or the like) is needed |
| An EffectCraft project does not show the picture you expected | Choose the composition to use under **Composition** in the asset's properties |
| Garbled text | Switch the display language in **Edit ▸ Preferences…**, **Interface**, **Language**. Subtitles are read as UTF-8 / UTF-16 / Shift_JIS |
| The layout is a mess | **Window ▸ Workspace ▸ Reset “name”** |
| The written disc does not play | Open the written folder or image in a software player (VLC and the like) and see whether ffprobe reads its streams, to tell where it stops |
| You want to report a problem | **Copy** in **Help ▸ System Compatibility Report…** gives your setup, and **Help ▸ Reveal Log Files…** gives the log since DiscCraft started (`disccraft.log`); add them to **Help ▸ Report an Issue…**. The logs of the two starts before are `disccraft.1.log` / `.2.log`, and what happened when DiscCraft stopped unexpectedly is in `crash-<day>.log` in the same folder |
| You want to know whether there is a newer version | **Help ▸ Check for Updates…** asks GitHub. If there is a newer version, it is shown with **Download** (which opens its release page). A copy installed from the Linux AppImage, .deb, .rpm or Flatpak is replaced with **Update and Restart** (once nothing is unsaved and no disc is being written, and no build, Transcode Now or Render runs: an update that is ready waits for them, then restarts DiscCraft). DiscCraft contacts GitHub only then, and at each start once that is turned on in Preferences ▸ General |
| A panel cannot be found | The **Window** menu has the name of every panel (one closed with × opens again from here) |
