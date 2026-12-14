# 12. Checking the Project

[Contents](README.md) · Previous: [11. Subtitles](11-subtitles.md#11-subtitles) · Next: [13. Previewing](13-preview.md#13-previewing)

> **In this chapter**
>
> - Find missing links and capacity issues before building

Choose **File ▸ Check Project…** (Shift+Ctrl+L), click the **Check Project** button on the right side of the **Build**
panel, or press F4. In the check window, mark items under **Check for** and press **Start** to run the checks. Results
are listed per item in two columns: **Name** and **Problem**. If an item has multiple problems, they are collapsed into
"{n} errors". A circle with an × appears before errors, and a triangle with an ! appears before advisories, so you can
distinguish them by shape even if colors are hard to see. The colors themselves are chosen to be distinct for all types
of color vision. The check list and results in the Build panel, as well as layer break verification (a circle with a ✓
indicates a good location), use the same icons.

![Check Project](../images/en/check/check.png)

| Category | What is checked |
|---|---|
| **Button Links** | Buttons with no destination or unset links, buttons outside the frame, non-existent default buttons, buttons the arrow keys cannot reach from the button a menu opens on, menus whose links lead only to other menus |
| **First play** | Whether First Play is set |
| **Orphans** | Timelines and menus that cannot be reached from any item (**Orphaned timeline**, **Orphaned menu**) |
| **End actions** | Items with an unset End Action |
| **Title Button** | Whether the Title Button is a menu |
| **Playlists** | Empty playlists and slideshows, Chapter Playlists with no entries, slides with invalid Duration |
| **Overrides** | Override settings |
| **Remote Menus** | Whether the Remote Menu is a menu. On a Blu-ray, a pop-up menu that no timeline chooses as its **Pop-up Menu**, and no slideshow as its **Remote Menu** (it does not appear on the disc) |
| **Overlapping Buttons** | Buttons with overlapping Highlights, menus with too many buttons |
| **Menu Total Size** | Menus without buttons, Duration, mixed 4:3 and 16:9 aspect ratios |
| **Disc capacity** | Whether capacity is exceeded, whether bitrate is too low |
| **Chapters and Trims** | More than 99 chapters, first chapter not at the beginning, incorrect order, chapters past the end of the video, chapters and trims that do not fit the GOPs of a video used as it is, an empty timeline without video (an error: drag a video onto it) |
| **Timeline Bitrate Too High** | Timelines on DVD where the total of video and Audio tracks used as-is exceeds 9.8 Mbps, or can only just be read from the disc together; and those whose sound (a WAV of seven or eight channels, for example) leaves converted video next to nothing. On Blu-ray, timelines with a clip whose own bit rate (**Transcode Settings**, or that of video used as it is) is more than the title's sound leaves it: the disc carries about 45 Mbps of video and sound together. An error when a clip used as it is cannot reach the player in time |
| **Subtitle Text Overflow** | Subtitles where text does not fit within title safe margins (11 or more lines at standard NTSC size, or long lines that cannot wrap). Shows Subtitle Track and in/out times. Also subtitles with characters that no font of the computer has |
| **Subtitle Spacing** | On Blu-ray (HD or PAL), subtitles with a gap of less than 5 frames from the previous subtitle on the same track. Not checked for DVD |
| **Playback Type** | On DVD, Chapter Playlist entries set to **Random** or **Shuffle** with 65 or more items: DVD selects only from the first 64. (Encore plays random and shuffle Chapter Playlists in order on DVD. DiscCraft writes them as configured) |
| **Track and title limits** | Limits such as 8 Audio tracks, 32 Subtitle tracks, 99 titles on DVD; a project without a timeline or slideshow |
| **Media files** | Offline, missing, or unreadable files, unsupported media formats, ROM content that cannot go on the disc, video converted because its GOPs are longer than a DVD takes, video used as it is whose GOPs are longer than a Blu-ray's |
| **Other** | Items not covered by the above categories |

An error (the circle with an ×) about a file, a chapter, a trim, a bit rate, or something empty stops the build at its
start; before, some of them stopped it after its conversions.

The **Build** button always runs checks before building. If problems are found, the **Check Project** dialog asks
**The project has problems, so the disc may not play correctly. Do you want to look at them?**: **Show** opens the check
window, **Ignore and Continue** builds anyway, and **Cancel** does neither.

## 12.1 Problems and What to Do

The words of the **Problem** column, in the order of the categories above, and what to do. In the words
below, ‹ › marks what DiscCraft fills in (a name, a number, a path). Several problems of one item fold under
**‹n› errors**; the line under the results counts the items (**‹n› items found.**).

| Problem | What to do |
|---|---|
| **The link is not set.** | Give the button a link in the Properties panel, or drag its pick whip onto where it goes |
| **A link goes to an item that no longer exists.** | Link it again to an item that is there |
| **The link chooses a button the menu does not have: the menu opens on its default button.** (with **First Play** or **Title Button** in front where it is the disc's) | Set the link again: to the menu, or to one of the buttons it has |
| **The button lies outside the frame.** | Move or shrink the button into the picture |
| **The default button does not exist.** | Choose one of the menu's buttons as its default button |
| **The arrow keys cannot reach this button from the button the menu opens on.** | Draw a route to it from another button (**View ▸ Show Button Routing**, Ctrl+7), turn **Automatically Route Buttons** back on, or remove the button. A DVD remote's number keys can still pick it, so this is a warning ([17.3](17-advanced.md#173-setting-routing-and-numbers-manually)) |
| **This menu's links lead only to other menus: nothing goes on to a title, stops, or returns.** | Link one of its buttons, or its end action, to a title, a playlist, **Stop** or **Last menu**. Otherwise the viewer can only move among these menus (each menu of the loop is listed) |
| **Resume does nothing here: no title's Menu button nor the Title button shows this menu.** | Link the button elsewhere, or make the menu a title's remote menu or the Title button's |
| **First Play is not set.** | Choose what the disc plays first in the disc's properties |
| **Orphaned timeline**, **Orphaned menu** | Nothing leads to it: link a button or an end action to it, or delete it |
| **The end action is not set.** | Set its end action in the Properties panel |
| **The end action is Resume, which only a menu can do: playback stops here.** | Choose another end action |
| **The slideshow has no slides.** | Add pictures to it, or delete it |
| **The playlist has no items.** | Add items with its `▶` button, or delete it |
| **The chapter playlist has no entries.** | Add chapters with **Add →**, or delete it |
| **There are more than 99 entries.** | A chapter playlist holds 99 entries: remove some |
| **A slide's duration must be from 0.5 seconds to 1 hour.** | Change the slide's duration |
| **No timeline opens this pop-up menu: choose it as the Pop-up Menu in a timeline's properties.** | As it says (a Blu-ray; [16.1](16-bluray.md#161-pop-up-menus)) |
| **Buttons overlap.** | Move or resize the buttons so that their highlights do not overlap (a DVD is not built otherwise) |
| **There are too many buttons.** | Remove buttons, or spread them over pages (**Add New Page**) |
| **The menu has no buttons.** | Add a button, or delete the menu: a menu without one cannot go on a disc |
| **The 16:9 menu has more than 18 buttons, so on a 4:3 television the highlights are not on the buttons.** | Use 18 buttons or fewer, or make the menu 4:3 |
| **The menu's duration must be from 1 to ‹limit› seconds.** | Change the menu's duration |
| **The menus mix 4:3 and 16:9: the disc shows every menu as ‹aspect›.** (or **The menus mix 4:3 and 16:9.**) | A disc has one menu aspect: make the menus the same |
| **The project needs about ‹size›, more than the disc holds (‹size›).** (or **The project does not fit on the disc: ‹reason›**) | Lower the bit rates, shorten the titles, or choose a larger disc |
| **The video's bit rate (‹rate›) is below ‹rate›: the picture may be poor. Shorten the titles or choose a larger disc.** (or **The video's bit rate is low: the picture may be poor.**) | As it says |
| **More comes before the layer break than layer 0 holds.** | Move the layer break earlier (**Layer Break** in the Build panel) |
| **More comes after the layer break than before it (layer 1 holds no more than layer 0).** | Move the layer break later |
| **There are more than 99 chapters.** | A title holds 99 chapters: delete chapter points |
| **The first chapter is not at the start.** | Put a chapter point at the timeline's start |
| **The chapters are out of order.** | Move the chapter points into order |
| **The timeline has no video: drag a video from the Project panel onto it.** | As it says |
| **Chapter ‹n› is past the end of the video.** | Delete the chapter point, or move it onto the video |
| **Chapters ‹n› and ‹n› fall in the same GOP of the video, which goes on the disc as it is.** | Delete one of them or move it further away, or give the video a transcode preset: converted video gets a GOP at each chapter |
| **Clip ‹n› is trimmed inside a GOP of its video, which goes on the disc as it is.** | Trim the clip again (its In and Out points snap to the GOPs), or give the video a transcode preset |
| **The video is converted for the DVD: it has a GOP of ‹n› frames, and a DVD takes ‹limit› at the most.** | Nothing needs to be done: the disc is fine. DVD-Video allows GOPs of 18 frames (NTSC) or 15 (PAL), so an MPEG-2 file with longer ones is transcoded like any other video, which takes time and a little of its quality. To have it on the disc as it is, make the file again with shorter GOPs, or trim the clip to a part without the long one |
| **The video goes on the disc as it is, with a GOP of ‹n› frames at ‹time›: a Blu-ray's has ‹limit› at the most. A quality preset converts it.** | A player need not play such a video, though many do, and it can start and jump only at the start of a GOP. To be sure, choose a quality preset under **Blu-ray Transcode** in the video's Transcode Settings (it takes time and a little of the quality), make the file again with GOPs of a second, or trim the clip to a part without the long one. ‹time› is counted from the start of the file |
| **The timeline's bit rate is too high.** | Lower the video's bit rate (**Transcode Settings**), or use fewer audio tracks or compressed ones. As an error: the video goes on the DVD as it is, and cannot be read from the disc in time with its sound. |
| **“‹clip›” goes on the disc as it is and cannot be sent in time at ‹time› beside the timeline's sound, so the build stops: it takes ‹needed› Mbps, and a Blu-ray has room for ‹rate› Mbps. Convert the clip or lower its bit rate, use Dolby Digital in place of LPCM, or use fewer audio tracks.** | An error. The clip's own video is too fast for too long: a player would have to keep more of it than its memory holds, and would run out of pictures there. Give the clip a transcode preset (**Transcode Settings**): converted video stays under what the sound leaves. Or use Dolby Digital in place of LPCM, or fewer audio tracks. Only the part of the clip that plays is looked at, together with the clips beside it, and short peaks do not count |
| **“‹clip›” goes on the disc as it is and takes about as much as a Blu-ray has room for beside the timeline's sound (‹rate› Mbps) at ‹time›: the build stops there if it cannot be sent in time.** | Too close to tell before the disc is made. If the build does stop, do as for the message above |
| **The bit rate chosen for “‹clip›” is more than a Blu-ray has room for beside the timeline's sound (‹rate› Mbps at most): the build stops if the video takes it.** | Choose no more than that rate for the clip (**Transcode Settings**), or use Dolby Digital in place of LPCM, or fewer audio tracks. DiscCraft does not lower the rate you chose (it only keeps a highest rate above the limit to it). Plain pictures take less than was chosen, so it is the converted clip that tells: if a player would not have it in time, the build stops once that clip is converted |
| **Subtitle overflow: subtitle track ‹n›, ‹time› to ‹time›**, **Subtitle overflow: slide ‹n›** (or **Subtitle text does not fit.**) | Shorten the subtitle or make its text smaller |
| **Subtitles are less than 5 frames apart: subtitle track ‹n›, ‹time› to ‹time›** (or **Subtitles are less than 5 frames apart.**) | Leave 5 frames between the subtitles (a Blu-ray needs them) |
| **No font was found on this computer for some characters of subtitle track ‹n› (the first at ‹time›): ‹characters›**, **No font was found on this computer for some characters of the subtitle of slide ‹n›: ‹characters›** (or **No font was found on this computer for some characters of the subtitles.**) | They would be boxes on the disc ([11.3](11-subtitles.md#113-appearance)): change or delete the characters |
| **No font was found on this computer for some characters of the menu: ‹characters›** | They would be boxes on the disc ([9.3](09-menus.md#93-text-and-shapes)): change or delete the characters |
| **On a DVD, random and shuffle play pick from the first 64 entries only.** | Use 64 entries or fewer, or play them in order |
| **There are more than 8 audio tracks.**, **There are more than 32 subtitle tracks.**, **A DVD holds at most 99 titles.** | Remove tracks or titles |
| **There is no timeline or slideshow to put on the disc.** | Make a timeline or a slideshow: menus alone are no disc |
| **The file is offline.** | Put the file back where it was, or point the asset at it again ([Editing and Replacing](05-assets.md#editing-and-replacing)) |
| **A file it uses is missing, or is not of the kind it needs.** | Choose another file for it |
| **The picture cannot be decoded, so the video cannot be converted for this disc.** | Convert the video in another application first ([Video That Cannot Decode Pictures](05-assets.md#video-that-cannot-decode-pictures)) |
| **The file cannot be read: ‹reason›** | It is empty, cut short, or not what its name says, or DTS that cannot go on a disc as it is (at another rate than 48 kHz, or over 1509.75 kbps): choose another file |
| **DiscCraft cannot decode its ‹DTS› sound.** | The sound of the file (DTS, Dolby TrueHD) has to be converted here: it is a menu's or a slideshow's, or the only sound of a video. Convert it in another application first, or give the timeline an audio track of another file. DTS can be an audio track as it is (48 kHz, up to 1509.75 kbps) |
| **The video is ‹3840x2160›: larger than a Blu-ray's 1920x1080, and Keep source video is on.** | Such a video cannot go on the disc as it is: choose a transcode preset for it, or turn **Keep source video** off ([HD Blu-ray safeguards](16-bluray.md#hd-blu-ray-safeguards)) |
| **Audio track ‹n› has DTS sound beside sound of another kind: DTS goes on the disc as it is, so only clips of the same DTS can be on one track.** | Put the clips of other sound on a track of their own, or use clips of one format |
| **Some videos of the title have DTS sound and others sound of another kind: DTS goes on the disc as it is, so it cannot play on with other sound. Give the timeline audio tracks.** | Make audio tracks for the DTS and for the other sound, each with clips of one format, or convert one kind of file beforehand |
| **Audio track ‹n›: “‹file›” would be converted to Dolby Digital, and Require LPCM for FLAC is on. Blu-ray LPCM takes a FLAC file used whole: not cut, moved or joined to another clip.** | Use the whole file from the start of the timeline on a track of its own, or turn **Require LPCM for FLAC** off ([Require LPCM for FLAC](16-bluray.md#require-lpcm-for-flac)) |
| **Audio track ‹n›: “‹file›” would be converted to Dolby Digital, and Require LPCM for FLAC is on. Blu-ray LPCM takes FLAC of 16 or 24 bits at 48, 96 or 192 kHz, in a speaker layout it has.** | Choose a FLAC file of such a form (one at 44.1 kHz has to be made 48 kHz in another application first), or turn **Require LPCM for FLAC** off |
| **The title plays without the ‹Dolby TrueHD› sound of its video, which DiscCraft cannot decode.** | Add the sound as an audio track, converted in another application (the Dolby TrueHD of an `.m2ts` copied out of a Blu-ray carries Dolby Digital, which plays: this one has none). Nothing, if the title is fine without it |
| **The ROM content cannot go on the disc: ‹reason›** | Choose the folder again, or take the disc's own folders (`VIDEO_TS`, `BDMV`) out of it |
| **The disc's size cannot be estimated: ‹reason›** | The reason names the file: replace it or take it out |
| **A layer lies outside the frame.** | Move the image or shape into the picture |
| **The layer break's timeline no longer exists.**, **The layer break is before the timeline's start.**, **The layer break is past the end of the video.** | Set the layer break again |
| **The manual layer break is used only on a dual-layer DVD (DVD9).** | Nothing, unless the disc should be a DVD9 |
| **The parental level is out of range.**, **A chapter's parental alternative cannot be used: the chapter must exist, its level be 2 to 8 and the alternative a video, at most ‹limit› in a timeline.** | Set the level or the alternative again in the Properties panel |
| **The DVD region is not one of 1 to 8.** | Choose the regions again (**Region Code** in the Build panel) |
| **The subtitles cannot be used: each must start before it ends and after the one before, and a picture subtitle needs its file and a place in the frame.** | Correct the subtitles' times in the timeline |
| **The project file does not hold together: it was changed outside DiscCraft.** | Open a copy DiscCraft saved, or report it with the file ([23.4](23-troubleshooting.md#234-reporting-and-new-versions)) |
