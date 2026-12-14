# 13. Previewing

[Contents](README.md) · Previous: [12. Checking the Project](12-check.md#12-checking-the-project) · Next: [14. Building](14-build.md#14-building)

> **In this chapter**
>
> - Try the disc without building it (Project Preview)
> - Play and check the built disc (Monitor)

## 13.1 Project Preview (Preview Without Building)

Choose **File ▸ Preview** (Alt+Ctrl+Space), or click the play button in the toolbar. This opens a window that plays your
current project using the built-in VM, without building it. Playback starts from First Play. If you choose **Preview
from Here** from the right-click menu on a menu or timeline, playback starts from there. You can also test menus with
overlapping buttons (the build process refuses to proceed until overlaps are fixed).
The window's size follows the disc's picture and the magnification; it cannot be resized or maximized by hand. At 100%
the picture is 480 lines high for a DVD (576 for PAL) in its 4:3 or 16:9 shape, and 1920 × 1080 for an HD Blu-ray; the
window holds it exactly. When that does not
fit the display, it shrinks until it does.

![Project Preview showing a menu](../images/en/preview/preview-menu.png)

The control bar at the bottom contains the following items, from left to right.

| Part | Content |
|---|---|
| Where it is shown | Click the screen icon to choose **In This Window** or **Full Screen on Display n**. Full screen, the disc's picture fills the chosen display (keeping its shape), and this window shrinks to the control bar and stays above it. On the full-screen side the arrow keys and Enter are the directional pad and Enter too, and Esc brings the picture back into this window |
| Magnification | Below the screen icons. **100%** (to start with) or **50%**. Choosing one resizes the window |
| Audio / Subtitles | Next to the speaker and subtitle icons, select the track to play (only while playing a title) |
| Current Item | Three lines. For a menu: Menu Name / Selected Button / Still or Motion. For a title: Title Name / Chapter / Playback Time |
| Title / Menu | The T button is the remote control's Title Button. The list button is the Menu button (on Blu-ray, the Pop-up Menu appears below it; [16.1](16-bluray.md#161-pop-up-menus)) |
| Directional Keys | Use the up, down, left, and right of the round directional pad to move between buttons. The center circle is Enter |
| Playback | Previous Chapter / Stop / Pause / Play / Next Chapter. Below these are **Run the End Action** and a field for the chapter number (**Go to Chapter**) |
| Exit | **Exit Here** (opens the item you are viewing and exits) and **Exit and Return** (returns to before opening) |

![Project Preview playing a title](../images/en/preview/preview-title.png)

- Closing the window with × is the same as choosing **Exit and Return**.
- Titles play with video and audio. When they finish, the End Action runs. Use the arrow keys and Enter for remote
  control functions, and Space to pause. The digits 1 to 9 press the menu's button of that number, and there are keys
  for the chapters, Title, Menu and the end action ([19.7](19-shortcuts.md#197-project-preview)).
- A Chapter Playlist plays entries in order (each chapter on the timeline up to the next chapter point). A Slideshow
  displays slides for their specified lengths while playing audio clips.

  > **Details**
  >
  > - Chapter numbers follow what is displayed on screen, so Previous / Next Chapter moves from there.
  > - Slides set to "Manual advance" remain on screen until the next chapter (or Enter).
  > - While a slide remains, audio stops just as it does on disc. It resumes from where it stopped when the next chapter
  >   begins.
  > - Slides move with Pan & Zoom, just like on disc. "Scale to Crop" fills the entire screen.
  > - Transitions between slides (Cross Dissolve, Dip to Black, Wipe) span across cuts, just as they do in the build.
  > - If you turn on the subtitle stream, slides created with **Create Subtitle** display their name (and description)
  >   as subtitles, just like on disc.
  > - A Chapter Playlist set to **Shuffle** plays all items once each in a random order. **Random** selects a random
  >   item each time (up to 99 times here), playing them like a standard player.
- Rendered Motion Menus (**File ▸ Render ▸ Motion Menu**) play the background video and Motion Buttons, looping from
  the loop point, just like on disc. Before rendering, or after changing the project, it displays the unrendered menu
  (the first frame of the background). HD Blu-ray Motion Menus also play here after rendering (or after building a disc
  using the same cache).
- A title's picture is shown at the disc's size (SD for a DVD, HD for an HD Blu-ray). A clip converted by a build or
  a transcode (**Transcode Now**) plays from the converted video in the build's cache ([14.6](14-build.md#146-about-output); or from
  its located transcoded file), so it looks as it will on the disc (the MPEG-2 of a DVD or an SD Blu-ray, and the
  H.264 of an HD Blu-ray; the sound is the source's). A clip not converted yet shows its source footage, and the status
  bar (and the box with the title's name and chapter, when the pointer is over it) says "Source footage (the build
  transcodes it)" (a converted clip, or one that goes on the disc as it is, says "The disc's picture").
- On an interlaced disc (a DVD, an SD Blu-ray, a 1080i Blu-ray), interlaced footage at the disc's frame rate (a
  camcorder's DV or 1080i, for example: what a build encodes with its fields kept apart) is shown as a TV shows it, one
  field at a time, 59.94 fields a second (50 for PAL). Motion is as smooth as when the disc plays, with no comb-like
  stripes of two fields on top of each other. So is footage of another frame rate (59.94p from a phone, a 24p movie, 50i
  on an NTSC disc, for example): each field shows the moment it has on the disc. Progressive footage of the disc's own
  frame rate is shown frame by frame.

## 13.2 Monitor (Playing Build Output)

Choose **Window ▸ Monitor** (F9). In the Monitor, use **Open Build Output** to read and play the `VIDEO_TS` / `BDMV`
folder from your exported directory. An ISO image or a DDP image is read in place, without taking its files out. You can use the remote control's directional keys, Title / Menu, Chapters, and
Audio / Subtitles. A Blu-ray's playlist shows its items in turn, each as its own title (a timeline, a slideshow or a
chapter playlist). The remote's chapter keys go through a timeline's chapters and on from its last chapter to the
next item. If you have not built the project, it displays the video and audio of the selected timeline directly
(press Space to play with sound. Subtitles also appear in their Color Set colors). DTS tracks do not play; the status bar
says so.
