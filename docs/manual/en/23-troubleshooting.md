# 23. Troubleshooting

[Contents](README.md) · Previous: [22. Limits and Rules](22-limits.md#22-limits-and-rules) · Next: [24. Glossary](24-glossary.md#24-glossary)

> **In this chapter**
>
> - Learn what to check first when things do not work
> - Learn what to include when reporting an issue

The issues are grouped by type. If you cannot find your problem, also try searching by task in
[1.3 Finding a Task](01-about.md#13-finding-a-task) and checking the [Glossary](24-glossary.md#24-glossary).

## 23.1 Screen and Assets

| Problem | What to do first |
|---|---|
| Cannot find a panel | The **Window** menu lists all panels (you can reopen them here even if closed with ×) |
| Panel layout is messed up | Choose **Window ▸ Workspace ▸ Reset "Name"** |
| Asset is "Offline" | You moved or renamed the asset file. Right-click in the Project panel and choose **Replace Asset…** to specify the new location. The other assets that moved with it are then found too |
| The pop-up menu does not appear with the remote | Is it a Blu-ray project? Is **Set as Blu-ray Pop-up Menu** checked on the menu's **Pop-up** tab? Is the menu chosen as **Pop-up Menu** in the Properties of the timeline it should pop up over (**Check Project…** warns about a pop-up no timeline chooses)? A pop-up shows only while a title plays (not over a menu) |
| No sound | Select the track to listen to using the speaker button in the Monitor header. DTS tracks do not play in the Monitor or Preview (but they are included on the disc). On Linux, you need the ALSA development package (such as `libasound2-dev`) |
| Garbled characters | Switch the display language in **Edit ▸ Preferences…**, **Interface**, **Language**. Subtitles support UTF-8 / UTF-16 / Shift_JIS and recognize the older encodings of other languages; if a file still comes out garbled, save it as UTF-8 |
| EffectCraft project does not look as expected | Select the composition to use in the **Composition** field of the asset properties |

## 23.2 Menus and Disc Behavior

| Problem | What to do first |
|---|---|
| Want to check disc behavior | Try it with **File ▸ Preview** (Alt+Ctrl+Space) before building ([13.1](13-preview.md#131-project-preview-preview-without-building)) |
| Menu does not appear | Check First Play, button links, and End Actions in the Flowchart ([10.2](10-navigation.md#102-flowchart)) |
| Buttons do not work | Check if highlights overlap (red border), and view arrow destinations with **View ▸ Show Button Routing** |
| Cannot reach hidden buttons | Check if a route extends from a reachable button: [17.4 Hidden Buttons and Easter Eggs](17-advanced.md#174-hidden-buttons-and-easter-eggs) |

## 23.3 Build and Disc

| Problem | What to do first |
|---|---|
| The build asks **The project has problems, so the disc may not play correctly. Do you want to look at them?** | Open **File ▸ Check Project…** and review the **Name** and **Problem** columns ([Chapter 12](12-check.md#12-checking-the-project)). If you cannot fix it, choose **Ignore and Continue** in the dialog ([12.1](12-check.md#121-problems-and-what-to-do)) |
| Content does not fit on disc | Check content size using the usage bar in the Build panel (**Refresh Usage**). Solutions are: reduce content, lower bitrate, or use a larger disc ([17.10](17-advanced.md#1710-monitoring-disc-size-while-working)) |
| Build takes too long | Converting incompatible assets takes time. You can finish this before building with **Transcode Now** ([5.3](05-assets.md#53-about-assets)). The number of simultaneous conversions and Windows hardware encoders are set in Preferences under [18.7](18-preferences.md#187-memory) |
| Cannot write to disc | If no recorder appears, check if a writable drive is connected and search again with **Refresh**. Write dual-layer DVDs to blank DVD+R DL discs. Writing is not yet supported on macOS and Linux; create an ISO image and write it with other software ([14.7](14-build.md#147-writing-to-a-disc)) |
| Written disc does not play in player | First check if it works in Project Preview. Check the player manual to see if it supports that disc type (DVD-R, DVD+R, BD-R, etc.). Opening the ISO image with a PC player helps determine if the issue is with the disc or the image |

## 23.4 Reporting and New Versions

| Problem | What to do first |
|---|---|
| Want to report an issue | Use **Copy** in **Help ▸ System Compatibility Report…** for environment info, and **Help ▸ Reveal Log Files…** for the log since this launch (`disccraft.log`), then attach them to **Help ▸ Report an Issue…**. The logs of the two launches before are `disccraft.1.log` / `.2.log`, and what happened when DiscCraft crashed is in `crash-<day>.log` in the same folder |
| Want to investigate playback compatibility in detail | Open the written folder or image in a PC player (VLC and the like) to see where it stops |
| Want to know if a new version is available | **Help ▸ Check for Updates…** asks GitHub. If there is a newer version, it is shown with **Download** (which opens its release page). A copy installed from the Linux AppImage, .deb, .rpm or Flatpak is replaced with **Update and Restart** (once nothing is unsaved and no disc is being written, and no build, Transcode Now or Render runs: an update that is ready waits for them, then restarts DiscCraft). DiscCraft contacts GitHub only then, and at each start once that is turned on in [Preferences ▸ General](18-preferences.md#181-general) |

## 23.5 Messages

What the status bar (and a few dialogs) say: what each means, and what to do when it asks for something.

| Message | Meaning / what to do |
|---|---|
| **DiscCraft started** | The window is ready |
| **Created a new project** | **File ▸ New Project…** made an empty project |
| **Redone** | **Edit ▸ Redo** brought the last undone change back |
| **Media read** | The imported files have been read (length, size, thumbnails) |
| **Usage updated** | **Refresh Usage** recounted the disc's size |
| **Check updated** | **Check Project…** looked again |
| **Imported as timelines** | **File ▸ Import ▸ Timeline…** made a timeline of each video |
| **Imported as a slideshow** | **File ▸ Import ▸ Slideshow…** made a slideshow of the pictures |
| **Imported the menu** | A PSD or PhotoCraft file became a menu |
| **Reading ‹name›…** | A PSD or PhotoCraft file is read before it is imported or placed; the window goes on meanwhile, and the import or placing happens once it is read |
| **Replaced the menu** | **Replace Menu…** or the Library's **Replace** swapped the menu's design, keeping its links |
| **Added a video clip** | A video went onto the timeline |
| **Added an audio clip** | A sound file went onto an audio track |
| **Added an audio track** | A new audio track was made |
| **Added a subtitle track** | A new subtitle track was made |
| **Copied the layer: select a button and choose Paste as Subpicture** | Next, select one button and choose **Edit ▸ Paste as Subpicture** |
| **Pasted as the button's subpicture** | The layer's shape is now the button's subpicture |
| **Wrote the metadata into the file** | The Metadata panel saved its fields into the file itself |
| **Build started** | The build runs; its progress is in the Build panel |
| **Build stopped** | **Stop** ended the build; what was transcoded is kept |
| **Writing the disc image** | The last step of an ISO build |
| **Taking out the disc image's files** | A disc folder is being made from a disc image ([14.6](14-build.md#146-about-output)) |
| **Transcode started** | **Transcode Now** runs |
| **Transcode stopped** | **Stop** ended the transcodes; what was done is kept |
| **Reverted to the original** | **Revert to Original** dropped a transcoded file chosen with **Locate Transcoded File…** |
| **Simulation finished** | **Simulate** has played the built disc through |
| **Writing stopped** | **Stop** ended writing a disc (a write-once disc cannot be used again) |
| **Import canceled** | The file dialog was closed without a file |
| **Save canceled** | The save dialog was closed without a place |
| **Video output turned off** | The video output window closed (Preferences ▸ Audio/Video Output) |
| **Command succeeded** | A change made in a panel went through (each change is a command, [25](25-commands.md)) |
| **Drag a video from the Project panel onto the timeline** | An empty timeline was made: drag a video onto it ([6.1](06-timelines.md#61-creation)) |
| **Choose an item to rename** | Select an item in the Project panel first, then **Rename…** |
| **Select a timeline first** | Select a timeline in the Project panel (or open one in the Timeline panel) first |
| **No timeline selected** | The Timeline panel has no timeline open |
| **A timeline's only clip cannot be removed** | A timeline needs a video; delete the timeline itself instead |
| **Open a menu first** | Open a menu in the Menu Viewer first (double-click it in the Project panel) |
| **A menu from the Library is made with New Menu or Replace Menu** | A menu preset cannot be placed into a menu: use **New Menu** or **Replace** |
| **The menu has no image or shape layers** | **Add the Menu's Layers as a Layer Set** needs pictures or shapes in the menu |
| **No library files (PSDs or pictures) in that folder** | **Import Folder…** found nothing to add |
| **The library is still adding files** | Wait until the files being added are in, then try again |
| **The library has no folder (Preferences ▸ Media)** | Choose the library's folder in Preferences ▸ Media |
| **A set needs a name** | Type a name for the new set |
| **Select an image or a shape in the Menu Viewer to apply this style** | Image and shape styles go on images and shapes |
| **Select a text or buttons in the Menu Viewer to apply a style** | Text styles go on a text or on buttons' text |
| **Select one text, button, image or shape to make a style of its look** | **New** in the Styles panel takes the look of one selected item |
| **Select a text, button, image or shape first** | **Drop Shadow…**, rotating and flipping need a selected item |
| **Copy a layer and select one button first** | **Paste as Subpicture** needs a copied layer and one selected button |
| **There is no room for the buttons on this menu** | Pasted buttons would not fit beside the others: make room or paste fewer |
| **Buttons overlap: fix them before building a DVD (Check Project)** | A DVD cannot have overlapping highlights: move or resize the buttons |
| **Drop the chapter marker on a button to link it** | A chapter marker dragged out of the timeline links only when it lands on a button |
| **Drop an image, a timeline, a slideshow or a playlist on the menu** | What was dropped cannot go onto a menu |
| **Drop audio, a video with sound or subtitles onto a timeline** | Only those make tracks on a timeline |
| **No files DiscCraft can import were dropped** | None of the dropped files is a kind DiscCraft reads ([5.2](05-assets.md#52-supported-files)) |
| **Select a button or an item with an end action first** | **Specify Link…** needs a button, or a timeline, slideshow, playlist or menu |
| **This timeline has no menu remote** | The remote's Menu button does nothing here, as on a player: set the timeline's **Remote Menu** |
| **Build first** | **Open Build Output** needs a build |
| **Enter a timecode, a frame number (45f) or milliseconds (1501.5ms)** | The layer break's place could not be read |
| **Enter a chapter number** | **Go to Chapter** takes a number |
| **A build or a transcode is already running** | Wait for it to finish or stop it |
| **A build or a transcode of this project is running. Stop it?** | Asked before closing the project, opening another or making a new one while a build, Transcode Now or Render runs: **Stop** stops it, and the project closes once it has ended (asking about unsaved changes then); **Cancel** keeps both. **File ▸ Exit** does not ask, as the window's close box; neither ends DiscCraft while a disc is being written |
| **Transcode Now or Render is running: wait for it, or stop it in the Progress panel** | The tip of the unavailable **Build** button: a build does not start while Transcode Now or Render works in the same cache (writing a disc image made before does not wait) |
| **There is no build result** | Build first |
| **The build thread ended** | The build ended unexpectedly: build again, and report it with the log if it repeats ([23.4](#234-reporting-and-new-versions)) |
| **The Blu-ray has no playlists** | **Import from Blu-ray** found no playlist in that folder: choose the disc's top folder |
| **Cannot find where to save settings** | The settings folder cannot be made ([2.4](02-getting-started.md#24-where-settings-are-stored)) |
| **The menu image has an invalid size** | The menu's picture could not be drawn at its size: check its background |
| **The command parameters are invalid** | A change could not be made: report it with the log ([23.4](#234-reporting-and-new-versions)) |
| **Cannot convert the ID to a number** | An item's number could not be read: report it with the log |
| **Undone** | **Edit ▸ Undo** took the last change back |
| **Can't Undo**, **Can't Redo** | The names of Undo and Redo in the Edit menu when there is nothing to undo or redo |
| **Deleted** | The selected item was deleted |
| **Saved: ‹path›** | The project was saved there |
| **Opened: ‹path›** | The project was opened |
| **Opened: ‹path›. Files not found: ‹n› (‹name› first). Choose Replace Asset… for one, and the others that moved with it are found too.** | The project opened, but files of its assets are no longer where they were. Show it where the named one is ([Editing and Replacing](05-assets.md#editing-and-replacing)) |
| **Other files found that had moved with it: ‹n›** | You showed one file with **Replace Asset…**, and other assets were found in the new place too |
| **Exported: ‹path›** | The color set was written to that file |
| **Blu-ray video set to ‹format›** | **Same as Source Frame Rate** gave the disc that format ([Matching the Disc's Frame Rate to a Video](05-assets.md#matching-the-discs-frame-rate-to-a-video)) |
| **Language: ‹name› (could not save: ‹error›)** | The language changed, but the setting could not be saved: the next start uses the old one ([2.4](02-getting-started.md#24-where-settings-are-stored)) |
| **The interface's theme changed** (or **The interface's theme changed (it could not be saved: ‹error›)**) | The light or dark look changed (and could not be kept for the next start) |
| **Build finished: ‹path›** | The build is done; the path is what it made |
| **The destination path is not valid.** | Choose another place to build to in the Build panel |
| **Cannot delete: ‹name› uses this asset.** | Take the asset out of that item first (an asset in use cannot be deleted) |
| **Select two or more buttons** | **Align** and **Distribute** need two or more selected buttons |
| **Create a timeline first** | Shown in place of a menu's items that need a timeline |
| **Import a video first** | Shown in place of a menu's items that need a video |
| **Select a timeline in the Project panel first** | Why a menu item is disabled: select a timeline first |
| **The video has no subtitles to take** | The video carries no subtitles that DiscCraft can take out |
| **The subtitles in the video are on the timeline already** | Nothing was added: the timeline's subtitle tracks have them all |
| **Added ‹n› subtitle tracks from the video** | Its subtitles became subtitle tracks |
| **Subtitles of the other clips: ‹extended› tracks extended, ‹added› added** | The subtitles inside the clips added since were put on the tracks there were (and on new ones) |
| **The source has no chapters to add** | The video carries no chapter marks |
| **Added ‹n› chapter points from the source**, **Replaced the chapter points with ‹n› from the source** | Its chapter marks became chapter points |
| **Subpictures created: ‹n›** | The buttons' subpictures were made from their layers |
| **Saved the menu as ‹path›** | The menu was written as a PSD |
| **Added page ‹n›. The pages are listed under the menu in the Menus panel; the arrows under the viewer go from page to page.** | A page was added to the menu |
| **Could not create the chapter index. Link at least one chapter button of the current menu to a timeline.** | As it says ([8.3](08-playlists.md#83-chapter-index)) |
| **Imported ‹n› files** | Dropped or chosen files became assets |
| **The file dialog could not be shown: ‹reason›** | The system's file dialog did not open: try again |
| **Cannot arrange the panels: ‹error›** | The workspace's layout could not be used: choose another workspace or reset it |
| **No control channel: ‹error›** | The MCP connection could not start ([21](21-mcp.md#21-using-disccraft-from-ai-agents-mcp)) |
| **Opened ‹address›** | The web page opened in the browser |
| **Saved the log: ‹path›** | The log was saved there, to attach to a report ([23.4](#234-reporting-and-new-versions)) |
| **Located the transcoded file: ‹file›** | **Locate Transcoded File for DVD…** (or Blu-ray) took that file |
| **Transcoding… (‹time›)**, **Transcode finished (‹time›)** | **Transcode Now** runs, and is done |
| **Cannot transcode: ‹reason›** | The transcode could not start or failed: the reason says why |
| **Chapters reached: ‹n›** | **Simulate** reached that many chapters of the built disc |
| **The built disc has ‹n› structural errors: the Build panel's Result lists them** | The disc the preview opened was checked in the background and has errors: the lines under **Simulate** in the Build panel say which file and what ([14.6](14-build.md#146-about-output)). Fix the project and build again |
| **Copied the structure check's report** | **Copy Report** put the check's report (in English) on the clipboard, to paste into a problem report |
| **The master timeline of this chapter playlist no longer exists.** | The chapter playlist's timeline was deleted: delete the playlist, or make a new one |
| **Add images from the options on the right.** | An empty slideshow: add pictures |
| **Open a menu to see its layers.** | The Layers panel shows the open menu's layers |
| **Added ‹name› to the library**, **Added ‹n› items to the library** | The items are in the library's set |
| **Added ‹n› items to the library; ‹n› files could not be taken** | Some files were not a kind the library takes |
| **Adding to the library: ‹n› of ‹n›** | Files are being added |
| **Could not add to the library: ‹error›**, **Could not save the library: ‹error›** | The library's folder could not be written: check it (Preferences ▸ Media) |
| **The library's file is missing: ‹name›** | A library item's file was moved or deleted |
| **Set deleted; ‹n› items moved to the User set** | The set is gone; its items are in **User** |
| **There is already a set named ‹name›** | Choose another name |
| **The set holds at most ‹n› styles** | Delete a style before making another |
| **The FilmCraft project has no sequences.** | There is nothing to take markers from |
| **Added ‹n› chapters from FilmCraft markers (‹n› left out)** | Markers became chapter points (some, such as ones past the end, were left out) |
| **FilmCraft (filmcraft-cli) was not found.** | Install FilmCraft, or put `filmcraft-cli` where DiscCraft finds it ([6.1](06-timelines.md#61-creation)) |
| **FilmCraft is exporting ‹name›…**, **FilmCraft is still exporting.** | Wait for the export to finish |
| **Made timeline ‹name› from FilmCraft (‹n› chapters)** | The exported video became a timeline with its markers as chapters |
| **Opened in PhotoCraft. Save there to update the menu.**, **PhotoCraft was not found; the PSD opened in its default app. Save there to update the menu.** | Edit the menu there; saving brings it back |
| **Updated the menu from PhotoCraft.** | The saved PSD was read into the menu |
| **Opened ‹name› in ‹application›. Save there to update it here.**, **Opened ‹name› in its default app. Save there to update it here.** | An asset opened in its editor: saving updates it here |
| **‹name› is offline.** | The asset's file is not there |
| **EffectCraft was not found.** | Install EffectCraft to make a motion menu with it |
| **Opened the menu in EffectCraft. Render it there; the movie becomes the menu's background.** | As it says |
| **Updated the menu's motion from EffectCraft.** | The rendered movie is the menu's background now |
| **Saved the frame: ‹path›** | The Monitor's picture was saved as an image |
| **Playing without sound: ‹reason›**, **Cannot play the sound: ‹reason›** | The sound device could not be used: check Preferences ▸ Audio/Video Output |
| **Playing the sound only (the picture cannot be decoded): ‹reason›** | The sound plays; the picture cannot be read ([Video That Cannot Decode Pictures](05-assets.md#video-that-cannot-decode-pictures)) |
| **Cannot play: ‹reason›** | The file cannot be played: the reason says why |
| **Preview opened: ‹path›** | **Open Build Output** opened the built disc |
| **The disc does not play in region ‹n› (Preferences ▸ Preview sets the player's region)** | The preview stands for a player of another region ([18](18-preferences.md#18-preferences)) |
| **The disc's parental level (‹n›) is above the player's (‹n›): it does not play** | The preview's player is set to a lower level (Preferences ▸ Preview) |
| **Autosave failed: ‹error›** | The copy for recovery could not be written: save the project yourself |
| **Recovered: ‹name›** | The autosaved copy was opened: save it |
| **The autosaved copy could not be opened: ‹error›** | Open the project itself instead |
| **Media cache cleaned: ‹n› files** | Preferences ▸ Media ▸ **Clean** forgot what it remembered of the media |
| **Wrote the metadata to the sidecar ‹name›** | A file that cannot hold metadata got it in a file beside it |
| **Too many workspaces; delete one first.** | Delete one of your workspaces before saving another |
| **Workspace: ‹name› (save failed: ‹error›)** | The workspace changed but could not be saved |
| **A disc is being written. Stop it or wait for it to finish first.** | DiscCraft does not close while it writes a disc |
| **The project has no disc label: make one with File ▸ Create Disc Label…, or link a file there.** | As it says ([14](14-build.md#14-building)) |
| **The disc label ‹path› is missing: link it again in File ▸ Create Disc Label…** | The label's file was moved or deleted |
| **Opened the disc label ‹path› in ‹application›.**, **Cannot open the disc label ‹path›: ‹reason›** | The label opened in its editor (or could not) |
| **The disc label ‹path› is linked to the project: save the project to keep it.** | As it says |
| **The disc label is no longer linked to the project (its file stays where it is).** | The link was removed; the file is not deleted |
| **Disc label made: ‹path›. In ‹application›, print it at 100 % (not scaled to fit) on the printer's CD/DVD paper.** | Print it as it says |
| **Disc label made: ‹path› (it could not be opened: ‹reason›)** | Open the file yourself |
| **‹message› It is linked to the project: save the project to keep it.**, **‹message› Some chapters did not fit even at the smallest size: shorten them there.** | Added to the message above |
| **Cannot make the disc label: ‹reason›** | The reason says why |
| **The disc's menu was not made: ‹reason›** | **Import from Blu-ray** took the playlist, but not the disc's first menu |
| **Imported playlist ‹n› of the Blu-ray: ‹n› clips, ‹n› chapters, ‹n› audio tracks** (and **Imported playlist ‹n› of the Blu-ray: ‹n› clips, ‹n› chapters, ‹n› audio tracks (left out: ‹streams›)**, **Its menu: ‹n› buttons.**) | The playlist became a timeline (streams DiscCraft does not read were left out; the motion menu has that many buttons). **‹stream› (not in clip ‹n›)**: that clip of the playlist has not got the same stream. An audio track is silent there; DTS cannot start partway, so its whole track is left out |
| **‹message› Taking the subtitles and sound out of the Blu-ray: ‹n› of ‹n›**, **‹message› Tracks added from the Blu-ray: ‹n›**, **‹message› Tracks added from the Blu-ray: ‹n› (not taken out: ‹streams›)**, **‹message› Not taken out of the Blu-ray: ‹streams›** | Its subtitles and DTS sound (and the Dolby Digital of Dolby TrueHD sound) are taken out after the import, and become subtitle and audio tracks. A Dolby TrueHD stream without Dolby Digital in it is named among those not taken out as **‹stream› (no Dolby Digital in it)** |

### Writing a Disc

What the Build panel says when a disc cannot be written ([14](14-build.md#14-building)).

| Message | What to do |
|---|---|
| **Choose the disc image to write.** | Choose an image (.iso) in the field below **Source:** |
| **Choose the disc image or the disc folder to build from.** | Choose it in the field below **Source:** |
| **The disc image cannot be found.** | The image was moved or deleted |
| **The file is not a disc image (it is not made of whole 2,048-byte sectors).** | Choose a disc image |
| **The image is larger than one layer, but its layer break is not known. DiscCraft writes it beside the images it builds (name.layerbreak.txt): build the disc image again with DiscCraft.** | Build the image again with DiscCraft |
| **Writing discs is not available on this system yet.** | Write the image with another application |
| **The recorder is not available.**, **No recorder** | Connect a recorder and press **Refresh** |
| **There is no disc in the recorder.**, **No disc** | Insert a blank disc |
| **The disc in the recorder (‹kind›) cannot be written.** | Insert a disc of a kind the recorder writes |
| **The disc is not blank. Insert a blank disc (or turn on Auto-erase rewritable discs for a rewritable one).** | As it says |
| **The disc is too small: the project needs ‹size›, the disc has ‹size›.** | Use a larger disc |
| **The disc is write-protected.** | Use another disc |
| **The recorder is busy. Wait a moment and try again.** | As it says |
| **The disc image cannot be read: ‹reason›** | The image could not be read from the drive it is on |
| **Verify failed: the disc differs from the image from sector ‹n›. Write it again on another disc.**, **Verify failed: the disc cannot be read back (‹reason›).** | As it says |
| **The drive does not tell where the dual-layer disc's first layer ends, so the layer break (sector ‹n›) cannot be placed.** | Use another recorder for dual-layer discs |
| **The disc's first layer is fixed at ‹n› sectors, but the image's layer break is at sector ‹n›. Use a blank DVD+R DL.**, **A writing stopped on this DVD+R DL before: the drive calls it blank, but its first layer is fixed at ‹n› sectors, so part of it may be written. Use a blank DVD+R DL.** | Use a blank DVD+R DL |
| **The image's first layer (‹n› sectors) is larger than the disc's (‹n› sectors).** | Move the layer break earlier and build again |
| **The written disc's first layer ends after ‹n› sectors, not at the image's layer break (‹n›).** | The recorder did not place the break: use another recorder |
| **The recorder failed: ‹reason›** | The reason is the recorder's; try another disc |
| **Verify stopped: the disc is written and closed, but not verified** | **Stop** during the verify: the disc is usable, only unchecked |
