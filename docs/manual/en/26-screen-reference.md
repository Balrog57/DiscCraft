# 26. Screen Reference

[Contents](README.md) · Previous: [25. Command Reference](25-commands.md#25-command-reference)

> **In this chapter**
>
> - Look up any control, choice, tip or name the window shows, and what it does

Every control of the window that the chapters before name only in passing, with what it does: the toggles and buttons
of each panel, the choices of each list, the tips that appear when the pointer rests on a control, and the names
DiscCraft gives items that have none of their own. The words are those of the screen (in English when the interface is
in English); ‹ › marks what DiscCraft fills in (a name, a number, a path). The messages of the status bar are
in [23.5 Messages](23-troubleshooting.md#235-messages), the problems of the project check in
[12.1 Problems and What to Do](12-check.md#121-problems-and-what-to-do).

## 26.1 Project Panel

| Item | What it does |
|---|---|
| The kind icons above the list | **Toggle the kinds of items shown**: click a kind's icon to show only that kind (click again: every kind); Ctrl+click adds or removes it |
| **Show / Hide Columns** | The right-click menu of the column headings: each column on or off |
| **DVD Transcode Settings** / **Blu-ray Transcode Settings** (columns) | The quality preset each asset is transcoded with for a DVD and for a Blu-ray ([Transcode Settings](05-assets.md#transcode-settings)) |
| The size column | **Estimated size on the disc after the build** |
| The type column | **Video file**, **Audio file**, **Image file**, **Subtitle file**, **Other file** |
| Properties with nothing chosen | **Nothing selected** |
| The columns hidden at first | **Dimensions**, **Media Category**, **Description**, **File Path** and **Bitrate**: turn them on with **Show / Hide Columns** |
| **N/A** in the transcode columns | A picture, a subtitle file or another file: nothing is transcoded |
| The chapters under a selected timeline | Columns **Chapter**, **Name**, **Timeline**, **Chapter In** (where it starts) and **Poster** (its poster frame); a click selects the chapter |
| The delete button | **Delete the selected item. Links to it become not set. An asset that is in use cannot be deleted.** |
| Files dragged over the window | **Drop to import ‹n› items into the project** |
| A project (`.dcproj`) dragged over the window | **Drop to open this project** |
| **Same as Source Frame Rate** | In a video asset's right-click menu on an HD Blu-ray: the disc's Blu-ray video takes the video's frame rate at its size ([Matching the Disc's Frame Rate to a Video](05-assets.md#matching-the-discs-frame-rate-to-a-video)) |

## 26.2 Properties Panel

### Disc

| Item | What it does |
|---|---|
| **Name:** | **Also the volume label of the ISO image (letters and digits only)** |
| **Override:** of First Play | Disabled with **Set the first play to a timeline, slideshow or playlist first** until First Play plays something |
| **Set Audio:** / **Set Subtitle:** | **No Change** keeps what the player has; a number picks that track (subtitles also **Off**) |
| **Size:** | **BD25 (25 GB)**, **BD50 (50 GB)**, **BD100 (100 GB, BDXL 3 layers)**, **BD128 (128 GB, BDXL 4 layers)** on a Blu-ray; DVD5 and DVD9 on a DVD |

### Timeline

| Item | What it does |
|---|---|
| **Override:** | Disabled with **Set the end action to a timeline, slideshow or playlist first** until the end action plays something |
| **Pop-up Menu:** | **The Blu-ray pop-up menu the remote's Pop-up Menu button opens over this timeline (menus set as a Blu-ray pop-up menu)** |
| **Parental level:** of the title | Its own level over the disc's; without one it shows **Disc's (none)** or the disc's level ("Disc's (3)"). On a Blu-ray: **A Blu-ray player whose parental age is below the level's does not play the title (levels 1 to 8: all ages, 6, 10, 13, 15, 17, 18 and 21)**; on a DVD: **A player set to a lower level asks for its password before the title plays** |
| **Parental Alternative:** of the title | **What plays in the title's place on a player below its parental level (not set: it stops)**; disabled with **Set a parental level first** |
| The **DVD Transcode Status** reasons | Why an MPEG-2 video that is otherwise a DVD's is transcoded for one: **A GOP of ‹n› frames at ‹time›: a DVD takes up to ‹limit›** (the longest one that plays), **Another shape (4:3 or 16:9) than its timeline's: black bars keep it**, **The pictures change their size, shape, frame rate or scanning on the way** or **Trimmed inside a GOP: with its clips cut at GOPs, it would go on the DVD as it is** (the long GOP is trimmed off, but a clip was cut at some other frame while the video was transcoded for it) |
| The **Blu-ray Transcode Status** reasons | Why a video is transcoded for a Blu-ray: **Not H.264 (nor HD MPEG-2 that fits the format)**, **Not 4:2:0 at 8 bits (10-bit or 4:2:2)**, **Interlaced, and the Blu-ray video is progressive**, **Progressive, and the Blu-ray video is interlaced**, **H.264 profile ‹profile›: a Blu-ray takes Main or High**, **H.264 level ‹n›: a Blu-ray takes up to 4.1**, **‹width› x ‹height›: not the Blu-ray video's size**, **‹rate› fps: not the Blu-ray video's frame rate**, **‹rate› Mbps on average: a Blu-ray takes up to 40**, **Pictures are missing in the middle (lost packets or a pause)**, **The pictures start more than a second after the sound, or at a place a disc cannot start at** (a recording cut without converting it, for example), **Shown turned (a phone held upright): turned as it is transcoded**, **Shown mirrored (a phone's front camera): mirrored as it is transcoded** or **The pictures change their size, shape, frame rate or scanning on the way** (a broadcast that goes from 4:3 to 16:9, for example) |

### Chapter

| Item | What it does |
|---|---|
| **Parental Alternative:** of a chapter | **The video a player set below the level plays in this chapter's place (a DVD parental block)** |
| **Parental level:** of a chapter | **Players set below this parental level play the alternative; players at it or above, and players with no level set, play the chapter**; disabled with **Choose an alternative video first** |

### Menu, button and the other items

| Item | What it does |
|---|---|
| **Motion Buttons** | **Set menu buttons to motion buttons**; the video settings are on the **(Motion tab)** |
| **Override:** of a button's link | Disabled with **Set the link to a timeline, slideshow or playlist first** |
| A shape's colors | **Fill, stroke and anti-alias colors with their opacity** |
| A link to an item that is gone | **(missing)** |
| A button without text | **(unnamed)** |
| **Color Set:** of a subtitle track | **Active in the Project** (the project's active set), **Custom**, **Timeline Default** |
| **Set as Blu-ray Pop-up Menu** (a menu's pop-up tab) | **A Blu-ray pop-up menu opens over the video of the timelines that choose it as their Pop-up Menu (in the timeline's properties). On a DVD, and when this is off, it is an ordinary menu.** Below it: **To see how the pop-up looks over the video, choose one of those timelines and a frame above (the viewer only).** |
| **Export Highlights in Rich Color** | **When enabled, rich color highlights are exported for Blu-ray as 256-color images.** |
| A menu's **Duration:** | A motion menu shows its video's length (**‹n› s (motion)**): **Without an end action the menu repeats (None: it stops on the last picture).** A still menu with a time: **Set an end action to leave the menu when the time is up.** |
| A button's **Transition:** | **Played after the button is activated, before its link.** |
| **Create Text Subpicture** of a button | The highlight takes the shape of the button's text (off: a frame) |
| Several buttons selected | **‹n› buttons selected**: a change goes to all of them |
| A subtitle's highlight group | **Track Setting (Group ‹n›)** uses its track's group; or a group of its own |
| A choice that cannot be used | Its tip: **Not available here.** |

### Slide and slideshow

| Item | What it does |
|---|---|
| **Transition:** of a slide | **Match slideshow setting** takes the slideshow's |
| **Manual advance** of a slide | **This slide holds until the viewer presses Next or Enter** |
| **Create Subtitle** | **Create a subtitle that matches the slide** |
| **Pan & Zoom** | **The picture moves slowly while the slide is up** |
| **Scale:** | **Scale and Apply Matte** (the whole picture, bars around it), **Scale and Crop** (filling the screen, the edges cut), **Do Not Scale** |

### Playlist

| Item | What it does |
|---|---|
| The `▶` button | **Add an item or remove the selected one**: **Specify Link** ▸ an item adds it, **Delete** removes the selected one |
| **Remove** | **Remove the selected entry (or double-click it)** |
| Its end action and override | Disabled with **Add an item to the playlist first** |
| An empty playlist | **Drag timelines, slideshows or chapter playlists here, or use ▶.** |

### Asset

| Item | What it does |
|---|---|
| An asset's **Use Maximum Render Quality** / **Use Frame Blending** | Shown as set in **Transcode Settings**; the tip says **Changed in Transcode Settings…** |

## 26.3 Character Panel

| Item | What it does |
|---|---|
| With nothing chosen | **Nothing is selected: these are the characters of the next text typed**; **Reset**: **The next text typed gets the default characters** |
| **Color:** ▸ **Own color** | A part of the text keeps a color of its own instead of the text's |
| **Whole text** | **Set the size, color, font and style of the whole text instead** (shown while a part of a text is selected) |
| **Font:** | **Default font** is DiscCraft's own face; a font that is missing shows **(not on this computer)**: **The default font is used instead** |
| `B` / `I` | **Faux bold**, **Faux italic** (thickened or slanted by DiscCraft) |
| `TT` / `Tt` | **All caps**, **Small caps** |
| `⇤` / `↔` / `⇥` | **Align left**, **Align center**, **Align right** |
| **At a width** | **Paragraph text: the lines wrap at this width (a vertical text's columns at this height). Dragging with a text tool draws such a box** |
| **Box height** | **The lines past this height are not drawn (a vertical text: the columns past this width)** |
| **Leading:** | **How far apart the baselines of the lines are; Automatic: 120 % of the size**; a +/− px value beside it is **Extra leading from an older project: choosing a leading takes it away** |
| **Tsume:** | **Takes this much of the blank around Japanese characters out** |
| **Mojikumi:** | **None**, **Half-width punctuation**, **Half-width punctuation at line ends**, **Full-width punctuation at line ends** or **Full-width punctuation** |
| **Kinsoku:** | **Where the lines of a text that wraps at a width may not break**: **None**, **Weak kinsoku**, **Strong kinsoku** |
| **Kinsoku method:** | **How a character that may not start a line is kept off it: taken into the line above, or the character before it taken down** |
| **Hanging punctuation** | **A full-width comma or full stop that does not fit hangs past the end of the line** |
| `aa` | **Anti-aliasing**: **None**, **Crisp**, **Strong**, **Smooth**, **Sharp** |
| **Characters:** | While a part of a text is selected: **‹n› to ‹n› (selected in the text)**, the characters a change goes to |

## 26.4 Library Panel

| Item | What it does |
|---|---|
| The eight icons at the top | **Toggle menu display**, **Toggle button display**, **Toggle image display**, **Toggle background display**, **Toggle layer set display**, **Toggle replacement layer display**, **Toggle text item display**, **Toggle shape display**: click one to show only that kind (again: every kind), Ctrl+click to add or remove it |
| **Set:** | **Select a library set**: **General** (DiscCraft's own), **User** (yours) and the sets you make |
| **Place** | **Place the selected item in the open menu** |
| **Replace** | **Replace the open menu with the selected menu, keeping its links** |
| **Set Background** | **Use the selected background in the open menu** |
| **New Menu** | **Create a new menu from the selected menu**; the right-click menu calls it **Create New Menu** |
| **Add Item** | **Save the open menu (or its selected button, text, image or shape) to the User set of the library** |
| **Delete Item** | **Remove the selected item from the library** |
| **Add Items from Files…** | **Copy files into the set shown: each is a menu, a button, a picture, a layer set or a replacement layer by its contents**; the file dialog lists **Library Files** |
| **Import Folder…** | **Make a set of the folder chosen and of each folder under it that has PSDs or pictures** |
| **New Set…** / **Rename Set…** / **Delete Set** | A set of your own; when one is deleted **Its items move to the User set** |
| The tip of the eight icons | **Click: this kind only (again: every kind). Ctrl+click: add or remove it.** |
| The shapes of **General** | **Rectangle**, **Rounded Rectangle**, **Ellipse**; in the Layers panel a shape placed in a menu is named **Shape: ‹name›** (a picture **Image: ‹name›**) |

The **General** set holds these menus: **Plain Dark**, **Plain Light** (buttons Play, **Setup** and Quit), **Bottom
Bar**, **Chapter Grid**, **Thumbnail Grid**, **Chapter Pages**, **Scene Pages** (with previous and next buttons),
**Left List**, **Marquee** (Play Movie, **Chapters**, **Extras** and **Setup**), **Chapter Strip** (four chapter
thumbnails with previous, main menu and next buttons), **Language Selection** (**Audio** and **Subtitles** buttons
that start with no link: link each to the menu or title that sets that stream, and a main menu button); these
buttons: **Wide Button**, **Small Button**, **Tile**, **Video Thumbnail**, **Full-Width Bar**; and
these backgrounds: **Black**, **Charcoal**, **Navy**, **Forest**, **Wine**, **Ivory**. The chapter menus work as chapter
index templates ([8.3](08-playlists.md#83-chapter-index)).

## 26.5 Styles Panel

| Item | What it does |
|---|---|
| The three icons | **Toggle text style display**, **Toggle image style display**, **Toggle shape style display** |
| **Apply** | **Puts the style on the selected text, the text of the selected buttons, or the selected image or shape** |
| **New** | **Keeps the look of the selected text, button, image or shape as a style of the User set** |
| An empty set | **No styles yet: select a text, button, image or shape and choose New** |

## 26.6 Timeline Viewer

| Item | What it does |
|---|---|
| The settings button above the tracks | **Timeline Display Settings** (what the tracks show) |
| The marker button | **Add Chapter at Playhead** |
| A track heading's speaker | **Hear This Track in Monitor** |
| A subtitle track heading's eye | **Show Subtitles in Monitor** |
| Right-click the ruler or a track | **Add Chapter Point Here**; on a chapter marker **Delete Chapter Point** |
| **Add Audio Clip Here** | The project's audio, or **(no audio assets)** when there is none |
| **Clear Video Clip** | Removes the clip and leaves its place empty |
| **Ripple Delete** | **Removes the clip and moves the clips after it up into its place** |
| With no timeline | **No timeline selected** |

## 26.7 Monitor

| Item | What it does |
|---|---|
| The transport buttons | **Previous Frame (Left Arrow)**, **Play / Stop (Space)**, **Next Frame (Right Arrow)** |
| The marker button | **Add Chapter at Playhead** |
| A subtitle on the picture | **Double-click to change the subtitle's text** |
| **Exit Preview** | Back to the editing view after **Open Build Output** |
| **Magnification** | **Fit** or a percentage (the Menu Viewer has the same list) |
| The time beside the buttons | The playhead's time (tip **Now**); **Stopped** with no timeline |
| The speed | **Playback speed (J slower, L faster, K stop). The sound keeps its pitch up to 2×; faster playback is silent.** |
| A video whose picture cannot be decoded | **The picture cannot be shown: ‹reason›** and **Play to hear the sound.**, with **This disc carries the video as it is, without converting it.** or **This disc would have to convert the video, which it cannot do.** |
| The box of a subtitle being typed | **Type the subtitle** while it is empty |
| Previewing the built disc | **Not previewing. Build first, then choose Open Build Output.** until then; a part of the disc that is not a menu shows **This PGC is not a menu (hidden PGC).** |

## 26.8 Slideshow Viewer

| Item | What it does |
|---|---|
| **Slideshow Options** | The options of the whole slideshow, below its slides |
| **Manual advance** | **Each slide holds until the viewer presses Next or Enter (DVD)** |
| **Random Pan & Zoom** | **Apply a random pan and zoom effect to all slides** |
| **Fit Slideshow to Audio Duration** | Shows every slide for the same time, so that the slideshow ends with its audio. The slides' own durations do not count while it is on |
| **Loop Audio** | Plays the audio again from its start while the slides go on |
| A slide whose picture is gone | **Image asset** |
| With the slideshow gone | **Slideshow not found** |

## 26.9 Chapter Playlist Viewer

| Item | What it does |
|---|---|
| **Chapter #** / **Entry #** | The headings of the timeline's chapters (left) and of the playlist's entries (right) |
| **Add →** | **Add the selected chapters to the playlist in chapter order (or double-click one). Shift+click picks a range, Ctrl+click one more, Ctrl+A every chapter** |
| **Remove** | **Remove the selected entry (or double-click it)** |
| An entry whose chapter is gone | **(missing chapter)** |
| With the playlist gone | **Chapter playlist not found** |

## 26.10 Viewer Tabs

A viewer with nothing open says **Choose a menu**, **Choose a timeline**, **Choose a slideshow** or **Choose a chapter
playlist**, and its tab's list shows **(No menu)**, **(No timeline)** or **(No slideshow)**. Dragging a viewer's tab
moves the panel (**Drag the tab to move the panel**).

## 26.11 Menu Viewer

| Item | What it does |
|---|---|
| The arrows under the canvas | **Show Previous Page**, **Show Next Page** of a menu with pages |
| The highlight buttons | **Show normal subpicture**, **Show selected subpicture highlight**, **Show activated subpicture highlight** |
| **New Guide…** | **Horizontal Guide** or **Vertical Guide**, at a **Position:** in pixels |
| A missing picture's name | **(missing)** |
| With the menu gone | **Menu not found** |
| The marks between the page arrows | Their tip: **Current page number: ‹n›** |
| **Magnification** | **Fit** or a percentage |

## 26.12 Build Panel

| Item | What it does |
|---|---|
| **Region Code** | **1 - United States, Canada**, **2 - Japan, Europe, South Africa, Middle East**, **3 - Southeast Asia, Korea, Hong Kong**, **4 - Australia, Mexico, Central and South America**, **5 - Russia, South Asia, Africa, North Korea**, **6 - China**, **7 - Reserved (undefined)**, **8 - Special venues such as aircraft** |
| The size list | **4.7 GB (DVD5)**, **8.5 GB (DVD9)**, **25 GB (BD25)**, **50 GB (BD50)**, **100 GB (BDXL, 3 layers)**, **128 GB (BDXL, 4 layers)** or **Custom**: **The disc's size, in gibibytes (1 GiB = 1,073,741,824 bytes)** |
| The Source field | Where the disc made before is: **The disc image (.iso) to build from** or **The folder holding VIDEO_TS or BDMV, or a drive**; **Source:** is **Current project**, **Disc image** or **Disc folder** |
| The usage bar's overhead | **What the disc adds to the video and sound: the headers of its packs and a navigation pack every half second** (a Blu-ray: **What the disc adds to the video and sound: the headers of its packets, its tables and its clock**); before an update **No usage information** |
| **Parental level:** | As the title's ([26.2](#262-properties-panel)): **A Blu-ray player whose parental age is below the level's does not play the disc (levels 1 to 8: all ages, 6, 10, 13, 15, 17, 18 and 21)**; on a DVD **A player set to a lower level asks for its password before the disc plays** |
| The problems | **No problems** when the check finds none |
| **Locate Transcoded File for DVD…** / **Locate Transcoded File for Blu-ray…** | Point an asset at a file transcoded elsewhere: the file dialogs **Transcoded Video for DVD** or **Transcoded Video for Blu-ray**, then **Its Sound (Cancel: None)**; **Revert to Original** goes back |
| **Stop** of the progress | **Stops the build; what is already transcoded is kept for the next build**; while a disc is written **Stops writing; a write-once disc stopped part way cannot be used again** |
| The Transcode Progress panel | **Nothing is being transcoded**; its **Stop**: **Stops the transcodes of the build or of Transcode Now; what is already transcoded is kept** |
| The Media panel | **No media is being read** |
| What each output makes | A folder: **Creates a disc folder (VIDEO_TS or BDMV) on the hard drive.** An image: **Creates an ISO disc image on the hard drive.** DDP: **Creates a DDP image on the hard drive for replication.** A disc: **Creates a disc to play in a ‹kind› player, a computer or a game console.** |
| The usage line | **‹size› used. ‹size› free.**; its tip is the breakdown (**Video and sound ‹size›, menus ‹size›, subtitles ‹size›, multiplexing ‹size›, ROM content ‹size›**); beside it **‹size› used for multiplexing.** and **‹size› used for DVD-ROM content.** (or **‹size› used for BD-ROM content.**); with a layer break also **Layer 0 (up to the layer break): about ‹n› of ‹limit›. Layer 1: about ‹n›, at most as much as layer 0.** and **Room left: ‹size› on layer 0, ‹size› on layer 1.** |
| The progress | **Preparing…**, **Transcoding ‹name›** or **Transcoding ‹title›: ‹n›% (‹time›)**, **Writing the disc image**, **Taking out the disc image's files**, with **Time left: about ‹time›**; after **Stop** **Cancelling…** (a disc: **Stopping…**). Its tip: **The window can be minimized: the taskbar button shows how far it is.** |
| The Media panel while it reads | **Reading ‹n› media files** and their names |
| The structure check (under **Simulate**) | **Checking the disc's structure…**, **Structure check: no problems** or **Structure check: ‹n› errors, ‹n› warnings** and the problems' lines ([14.6](14-build.md#146-about-output)). **Copy Report**: **Copies the check's report (in English, as disccraft-cli check-disc prints it), with each problem's object and numbers.** |
| The **Layer Break** group (a DVD) | **Used for a dual-layer disc (8.5 GB).** Without a set break: **The build breaks at the first cell boundary past the middle of the image.** A set break takes **A timecode, a frame number (45f) or milliseconds (1501.5ms)** or **Playhead** (**Set the break at the timeline's playhead**): **The build starts a cell (not a chapter) at this frame. Layer 0 must be at least as large as layer 1.** A timeline that is gone shows **(missing)**. After an image build: **Last built image: ‹name›**, **Layer break at sector ‹n› (‹way›): layer 0 ‹n› / layer 1 ‹n› sectors**, then **As set.**, **Not where it was set (frame ‹n›).** or **The break is not at the start of a cell.**; after a folder build: **A folder has no layer break: build an image to check it.** |

### Writing to a disc

| Item | What it does |
|---|---|
| **Run test before writing** | Disabled on Windows: **Windows' disc writing (IMAPI2) has no test mode: the disc is written at once** |
| **Verify the disc after writing** | **Reads the disc back and compares it with the image, sector by sector, before it comes out** |
| The steps | **Erasing the disc**, **Formatting the disc** (a BD-RE, for an image larger than Windows' format holds), writing, **Closing the disc**, **Verifying the disc** |
| **Next Disc** | Asks for the next blank disc when several copies are written |
| The end | **Disc written**, **Disc written and verified**, or **The disc could not be written** with the reason |
| The recorder's disc | **‹kind›, blank, ‹size› free**, **‹kind›, rewritable, with data on it**, **‹kind›, not blank**, **‹kind›: cannot be written**, **‹kind›: cannot be written (a disc already written and closed, or a pressed one)**, **‹kind›: a writing stopped on it before (its first layer is fixed), so it cannot be written**, **‹kind›: being written**, or **No disc** / **No recorder** |
| Several copies | **Writing the disc (copy ‹n› of ‹n›)**, **Disc written. Insert the next blank disc.**, **Insert a blank disc for copy ‹n› of ‹n›.**; at the end **‹n› discs written and verified** or **‹n› discs written** |
| **Stop** while verifying | **Verify stopped: the disc is written and closed, but not verified** |
| When it fails | The messages and what to do: [Writing a Disc](23-troubleshooting.md#writing-a-disc) |

## 26.13 Project Preview

| Item | What it does |
|---|---|
| The window's title | **Project Preview**, **Project Preview (Blu-ray)** or **Project Preview (Full Screen)** |
| The screen icon | **Where the picture is shown**: **In This Window** or Full Screen on Display n (its size and place) |
| **Exit Here** | **Close the preview and open what it shows** |
| **Exit and Return** | **Close the preview and go back to where you were** |
| **Go to Chapter** | Asks for a number (**Enter a chapter number** when it is not one) |
| The remote's buttons | **Arrows and Enter of the remote** |
| **Magnification** | 100% or 50% |
| Full Screen on a display | **Shown full screen. Esc there brings it back into this window.** |
| What plays | Where the disc is; **Paused ‹time›**; **Stopped** or **Stopped. Press Play to start again.** when it has stopped |

## 26.14 Dialogs

| Dialog | Items |
|---|---|
| **New Project** | **Name and Location** (the name starts as **Untitled**; the **▾** beside the location is a menu of the folders used before, **No recent folders** at first); the summary lines **Audio: Dolby Digital (AC-3) 192 kbps stereo, 448 kbps 5.1 (AC-3 and WAV sources are kept)** and **Bitrate: automatic, to fit the disc (video up to 9.8 Mbps)**; Blu-ray sizes **BD100 (100 GB, BDXL 3 layers)** and **BD128 (128 GB, BDXL 4 layers)** |
| More of **New Project** | **You can change the authoring mode and TV standard later in the disc properties.** **Leave the location empty to choose where to save later.** The summary lines also say **Video: ‹codec›, ‹width› x ‹height›, ‹rate› fps (files that fit go on as they are)**, **Video: MPEG-2, ‹width› x ‹height›, ‹rate› fps, progressive**, **Bitrate: ‹target› Mbps on average, up to ‹rate› (more when the disc has room, less when it is short)** and **Standard definition: HD sources are converted down to SD.** |
| The start dialog | **No recent projects** until a project is opened; a recent project's **Remove from List** |
| **Transcode Settings** | **Don't Transcode**: **This video goes on the disc as it is: it is not transcoded**; **Automatic**: **The project's Blu-ray format and codec, at the rate that fits the disc**; the project's row: **The project's settings: its TV standard and Blu-ray format**; **New Preset** (**No presets yet** while there is none). Notes on presets that do not apply: **SD titles are made on an SD Blu-ray (the project's Blu-ray video, Transcode Defaults…)**, **HD titles are made on an HD Blu-ray (the project's Blu-ray video, Transcode Defaults…)**, **An SD Blu-ray's titles all take the project's codec (Transcode Defaults…)**, **A DVD preset is an SD Blu-ray's in MPEG-2 (Transcode Defaults…)**, **Film shown by 3:2 pulldown is a DVD's**, **The project's Blu-ray video is SD: an asset's own format is chosen on an HD Blu-ray (Transcode Defaults…)** |
| A quality preset | **Peak**: **The highest rate a moment of the video may take**; **Quality**: **How hard the encoder looks for movement, 1 to 5: lower is faster, and the picture is a little worse at the same bit rate**; **Use Maximum Render Quality**: **Scales with a sharp filter (Lanczos): fine detail does not shimmer when made smaller and stays crisp when made larger. Slower**; **Use Frame Blending**: **When the disc's frame rate differs from the video's, a picture that falls between two frames mixes them instead of repeating one** |
| A quality preset's **Encoding** | **VBR, 1 Pass**, **VBR, 2 Pass** or **CBR, 1 Pass** ([Quality Presets](05-assets.md#quality-presets)); **Edit Quality Presets**: **Named video bit rates and encodings, offered in Transcode Settings. They are kept with DiscCraft's settings, for every project.** |
| **Set Timeline User Operations…** (and a menu's) | The operations a player may be kept from: **Play or search by time**, **Play or search by chapter**, **Go up**, **Time or chapter search in the title**, **Subtitle menu**, **Audio menu**, **Angle menu**, **Select and activate buttons**, **Leave a still**, **Change audio**, **Change subtitles**, **Change angle**, **Change karaoke mix**, **Change display mode** and the others; **Allow All** clears them; the Properties panel shows **All allowed** when none is kept |
| **User Operations** | **Checked operations are allowed. Uncheck the ones the viewer may not use (DVD).** All of them: **Play or search by time**, **Play or search by chapter**, **Play a title**, **Stop**, **Go up**, **Time or chapter search in the title**, **Previous Chapter**, **Next Chapter**, **Fast forward**, **Rewind**, **Title button**, **Menu button**, **Subtitle menu**, **Audio menu**, **Angle menu**, **Chapter menu**, **Resume**, **Select and activate buttons**, **Leave a still**, **Pause**, **Change audio**, **Change subtitles**, **Change angle**, **Change karaoke mix**, **Change display mode**. The Properties panel shows **All allowed** or **‹n› prohibited** |
| **Create Disc Label** | **Printable area:** **Wide printable (22 to 118 mm)** or **Standard printable (43 to 118 mm)**; the label's layers **Picture** and **Guides (hidden, not printed)**; **Link a Disc Label** picks a label made elsewhere (**Disc label** files or **All files**); the chapter list is disabled with **No chapter has a name of its own**; a label opens in DesignCraft or in **the default app** |
| More of **Create Disc Label** | **Makes the disc's face at its real size in DesignCraft, to print on a printable disc on the printer's disc tray.** (or **DesignCraft was not found: makes the disc's face at its real size for PhotoCraft instead, to print on a printable disc on the printer's disc tray.**); **Found beside the project: ‹name›**; **The label made is linked to the project and kept when the project is saved (an earlier label's file stays where it is).**; the disc's sizes: **As the disc's package says; set the printer's disc settings the same.**; **The chapter names (‹n›)** |
| **Import from Blu-ray** | It starts with **Import from Blu-ray: choose the disc's drive or folder**; **Show playlists shorter than a minute**; a playlist whose clips are not there shows **Clip files are missing**, and one of HEVC video (an Ultra HD Blu-ray's, not imported) **HEVC video (Ultra HD Blu-ray) is not imported**; in the sound column, a format that is not read (such as DTS-HD LBR) shows as **‹sound› (not read)**, and Dolby TrueHD, which is read for the Dolby Digital it carries, as **‹sound› (its Dolby Digital)** |
| More of **Import from Blu-ray** | **Make the disc's menu a menu too**: **The first menu the disc shows becomes a menu with a button for each of its buttons that plays something, at the same place, linked to the timelines of what it plays. A draft to arrange further.** Below: **The playlist's clips are laid out in order with its chapters, the sound DiscCraft reads (LPCM, AC-3) and its subtitles (PG). Encrypted discs cannot be read; a disc image is read once it is mounted as a drive.** |
| **Image Script…** / **FAB Image Script…** | **Folder of the Pictures**; the color picks **Background** and **Fill / Color 1**; the position **Absolute** |
| **Map Colors** (after an image script is chosen) | **Click the picture to pick the color of the chosen item.** **Any other color in the pictures is transparent.** The script: **‹file›: ‹n› subtitles**, or **‹n› pictures are not found, such as ‹path›**; an offset that cannot be read: **The offset is not a timecode.**; at the end **Read ‹n› subtitles** |
| **Link** (Ctrl+L) | Its heading says what it sets: **Link of the button**, **End Action** or **This link** |
| **Link** of several buttons | Its heading: **Link of ‹n› buttons** |
| The **Metadata** panel | **Reload**: **Reads the file's metadata again**; the keywords: **Separate several with ;** |
| More of the **Metadata** panel | The rating: **None**, **Rejected**, ☆, ★ to ★★★★★; a file whose metadata is beside it says **From the sidecar file ‹name›** |
| **Playlist Name** | The name of a new playlist, **Untitled Playlist** at first |
| The name of a new playlist | The **Playlist Name** dialog asks **Enter a name for the playlist:** |
| **Import FilmCraft Markers…** | **All markers** or **Chapter markers only** |
| The sequences of **Import FilmCraft Markers…** | **‹name› (‹n› chapter markers, ‹n› markers)** |
| **Interpret Footage…** | The pixel aspect choices include **SD NTSC (0.9091)** and **SD PAL (1.0940)** for pictures |
| More of **Interpret Footage…** | A file whose own pixel aspect cannot be read: **Unknown** |
| **System Compatibility Report…** | **Operating system**, **CPU** (with **— 4 or more are recommended for converting video** under four threads), **System language**, **Settings folder**, **Log folder**, **Cache of Craft documents**, **DVD output** (**VIDEO_TS folder / ISO: MPEG-2, AC-3, LPCM, DTS (as it is), subpictures**), **Blu-ray output** (**BDMV folder / ISO: MPEG-2 (SD), H.264 1080p / 720p, AC-3, LPCM, PG subtitles, IG menus**); a version built from source says **development build** |
| More of **System Compatibility Report** | **CPU** says **‹n› hardware threads**; **Copy**: **Copies the report, to paste into a problem report.** |
| **Recover Unsaved Work** | A project never saved is listed as **Untitled project** |
| The file dialogs | The filters **DiscCraft project**, **Video files**, **Image files**, **Menu files**, **Library Files**, **All files** |
| **About DiscCraft** | **DVD and Blu-ray authoring.** **Version ‹version›**, **License: ‹license›** |
| **Add Chapter Points at Interval** | **Chapter points are added at every interval from the start.** **‹n› chapter points will be added.** |
| Closing or opening with unsaved changes | **Save changes to ‹name›?**: **Yes** saves, **No** does not, **Cancel** stays |
| **Build Failed** | **The build stopped with this error. What was already transcoded stays for the next build.** and the error; **Copy** copies it, **OK** closes |
| **Not Enough Free Space** | **The build needs about ‹size›, and there is ‹size› free where it writes (‹folder›). It would stop when the drive is full.** **Cancel** starts no build; **Ignore and Continue** builds all the same (the need is an estimate) |
| **Project Not Opened** | Why a project could not be opened (from **File ▸ Open Project…**, the recent projects, a dropped file or the command line): [23.5](23-troubleshooting.md#235-messages). The project that was open stays; **OK** closes |
| **Project Not Saved** | Why the project could not be saved: a full or missing drive, a write-protected folder. **The changes are still in the window. File ▸ Save As… saves them under another name or in another folder.** |
| **Files Not Beside the Project** | **The project is saved, but files made for it could not be put beside it. They are still in the temporary folder, which the system may empty: ‹names›**: subtitles or sound taken out of a disc or video, or pictures and PSDs, from before the first save. **Make room on the drive, or allow writing in the project's folder, and save again.** |
| **File ▸ Import ▸ Menu…** and the others | The file dialogs **Import as Menu**, **Import as Pop-up Menu**, **Import as Menu Page** |
| **Add Audio Track** / **Add Subtitle Track** with nothing to add | **Import an audio file or a video with sound first.** / **Import a subtitle file (.srt) first.** |
| An empty submenu | **(none)** |

## 26.15 Pick Whips

The small circle beside a link field or an asset field:

- A link field's: **Drag onto an item in the Project panel, a box in the Flowchart, a button in the Menu Viewer or a
  chapter marker to link it**
- An asset field's: **Drag onto an asset in the Project panel to use it**

## 26.16 Layers Panel

A layer's lock is **locked** or **unlocked** (as a screen reader reads it); click the lock to change it.

## 26.17 Preferences

The tips and notes of Preferences ([18](18-preferences.md#18-preferences)).

| Preference | Its tip or note |
|---|---|
| **Default TV standard:** | **Used as the TV standard of new projects.** |
| **Playback quality:** | **How large the Monitor plays a title's pictures: High at full size, Draft at half, Automatic at half only for HD larger than 1280 × 720.** |
| **Autosave:** | **Keeps a copy of a project with unsaved changes. If DiscCraft ends unexpectedly, the next start offers to recover it.** |
| **Check for updates at startup** | **Asks GitHub for a newer release each time DiscCraft starts. Off: DiscCraft asks only when you choose Help ▸ Check for Updates….** |
| **Still duration:** | **The slide duration of new slideshows.** |
| **Subtitle duration:** | **The length of a subtitle added in the Monitor.** |
| **Audio language:** / **Subtitle language:** (Timelines) | **The language of new tracks (a code such as ja or en). Empty uses the disc's audio language.** |
| **Snap subtitle clips** | **A subtitle clip dragged in a timeline snaps to the edges of the subtitle clips, the chapter points and the playhead near it.** |
| **Audio output device:** | **Where playback in the Monitor and the previews sounds, from the next time it starts. A device that is no longer there gives way to the system's default.** |
| **Video output:** | **The picture of the title the Monitor or a preview plays, shown full screen on another display or in a window of its own. Esc in that window turns it off.** The displays: **Display ‹n›: ‹width› x ‹height›**, or **Display ‹n› (not connected)** |
| **Media Cache Database ▸ Clean** | **Forgets the lengths, sizes and thumbnails remembered of media files; they are read again when needed**; afterwards **Media cache cleaned: ‹n› files** |
| **Transcodes at a time:** | **A build and Transcode Now convert several titles at once, one for every processor core. Each takes memory of its own: choose fewer to leave more for other applications.** |
| **Use the hardware encoder for HD H.264** | **‹name›: the Blu-ray's 1080p and 720p H.264, several times as fast. Interlaced H.264 (1080i, standard definition) too, when the graphics card can encode fields. MPEG-2 stays on the processor, as does a video the encoder fails on.**; without one **This computer has no hardware H.264 encoder** (tip: **No hardware H.264 encoder was found.**) |
| **Hardware encoding:** | **How the hardware encoder weighs speed against picture quality. On NVIDIA's encoder Balanced is about 1.4 times as fast as Best Quality with the same pictures; other makers' encoders weigh it their own way.** |
| **Use the graphics card to scale and convert pictures** | **Pictures that cannot be passed on as they are (RGB sources, stills, a DVD's pictures) are scaled and converted on the graphics card, filtered much as Use Maximum Render Quality does. Faster mainly when small pictures are enlarged for a Blu-ray. Without a graphics card the processor does it.** |
| **Player region code:** / **Player parental level:** (Preview) | **The player the previews stand for. A disc that is not for its region, or whose parental level is above the player's, does not play.** |
| **Button Routing** (Menus) | **Saved with this project, so every computer builds the same routes.** |

## 26.18 Workspaces

| Item | What it does |
|---|---|
| **Window ▸ Workspace ▸ Reset “‹name›”** | Puts the panels back: a workspace of your own as it was saved, a built-in one as it starts |
| **New Workspace…** | Saves the panels as a workspace; a name already used shows **A workspace with this name is replaced.** |
| **Delete Workspace** | A workspace of your own; with none it lists **(none)** |

## 26.19 Flowchart

| Item | What it does |
|---|---|
| **Link list** | A fold under the Flowchart that lists the links as text: each menu (**Menu: ‹name›**) with its buttons' links, and each title's end (**Timeline: ‹name› → end action: ‹target›**) |
