# 16. Making a Blu-ray Disc

[Contents](README.md) · Previous: [15. Making a Disc Label](15-labels.md#15-making-a-disc-label) · Next: [17. Advanced Techniques](17-advanced.md#17-advanced-techniques)

> **In this chapter**
>
> - Create a Blu-ray disc
> - Use features specific to Blu-ray (HD video, pop-up menus, etc.)
> - Make a pop-up menu shown over the playing video ([16.1](#161-pop-up-menus))

You can build the same project as a Blu-ray. Switch the authoring mode in **File ▸ Project Settings…** or the **Disc**
panel, and choose the video size SD (MPEG-2) / HD (H.264) in the **Disc** panel.

![Blu-ray project](../images/en/bluray/bluray-window.png)

![Blu-ray build panel](../images/en/bluray/bluray-build.png)

- Blu-ray video is either SD (720×480 / 720×576) or HD. For HD, 1080p (23.976 / 24) and 720p use H.264, while 1080i
  (59.94 / 50) uses MPEG-2.

  > **Details**
  >
  > - If you set the disc's **Blu-ray codec** to **H.264 (every format)**, 1080i also uses H.264 (as interlaced frames.
  >   The bitrate follows H.264 standards).
  > - For SD, you can use MPEG-2 like DVD, or if you choose **H.264 (every format)**, it uses 720×480 / 720×576 H.264
  >   (as interlaced frames. Pixel shape matches the title's 4:3 / 16:9 aspect ratio. The bitrate is determined
  >   similarly to HD H.264. Menus remain MPEG-2).
  > - If you choose **MPEG-2 (every format)**, 1080p and 720p also use MPEG-2 (as progressive frames at that format's
  >   frame rate. The bitrate follows MPEG-2 standards).
  > - You can also select the codec for each video (**Transcode Settings…**. See [5.1](05-assets.md#51-how-to-import)).
  > - Some 1080 formats have a width of 1440 (1440x1080 at 59.94i / 50i / 23.976p / 24p). These are HDV or AVCHD sizes,
  >   where pixels are horizontally elongated for 4:3, making them appear as 16:9.
  > - Video is created at a width of 1440, while menus and subtitles remain at 1920×1080 as per Blu-ray specifications.
  > - Media shot at 29.97 fps or 25 fps becomes HD at the same speed if you choose 1080i 59.94 / 50 (Blu-ray specs do
  >   not include 1920×1080 at 29.97p / 25p, so each frame is split into two fields for 1080i).
  > - The bitrate for HD video is an average of 12 Mbps for H.264 and 25 Mbps for 1080i MPEG-2.
  > - If titles are too long to fit on the disc, the bitrate is automatically lowered until it fits (down to 3 Mbps for
  >   H.264 and 8 Mbps for MPEG-2. If it still does not fit, the build fails).
  > - The capacity meter and the project check also estimate based on this bitrate.
  > - `.m2ts` / `.mkv` / `.mp4` / `.mov` files containing H.264 that can be placed directly on Blu-ray, at exactly the
  >   disc's frame rate, are recorded without conversion (see [5.1](05-assets.md#51-how-to-import)). 24 fps on a 23.976
  >   disc is converted.
- Blu-ray supports only HDMV (no BD-J), and menu creation is the same as for DVD.
- **Pop-up Menu** is a Blu-ray menu shown over the video while it plays ([16.1](#161-pop-up-menus)).
- HD (1080p, 720p) uses H.264, and clips are connected by IDR frames, so they appear exactly at the trimmed position
  (this also applies to clips converted for DVD. MPEG-2 files inserted directly cut at GOP boundaries).
- DTS, of files and of videos, can be included on Blu-ray just as on DVD (the core only).
- Subtitles for HD or PAL Blu-rays must have a gap of at least 5 frames from the previous subtitle in the same track.
  The project check flags this (**Subtitle Spacing**).
- The build process is the same (**File ▸ Build ▸ Folder…** / **Image…**). The folder becomes `BDMV` instead of
  `VIDEO_TS`. Project Preview and Monitor play back the built Blu-ray, including pop-up menus.

### HD Blu-ray safeguards

Two check boxes below **Blu-ray codec** in the **Disc** panel. Both are off at first, and they can be turned on only
for an HD Blu-ray.

- **Keep source video**: stops the build when a title's clip cannot go on as it is at its exact source frame rate,
  instead of converting it. Its tip: **Stop if a title clip cannot be copied at its exact source frame rate. A clip's
  own transcode preset still applies.** A transcode setting chosen for the asset is still used. Menus and the video
  that fills gaps between clips are not covered
- **Reject audio truncation**: stops the build when sound that starts at or after the end of a title's video would be
  left off (when it is off, a title is as long as its video, and that sound does not go on). Its tip: **Stop if the
  build would drop audio units at or beyond the end of the video.** It does not add sound formats, prevent
  re-encoding, or check that all of the source's sound survived editing

A project switched to SD with either on shows **Turn off the active HD-only options to build in SD.** Turn it off with
its check box before building (in SD neither can be turned on).

For format references and source-to-disc checks, see [Blu-ray format qualification](../../bluray-format-qualification.md).

### Require LPCM for FLAC

A FLAC file used whole on a timeline's audio track goes on a Blu-ray as LPCM, without loss, when the disc's LPCM can
hold it ([5.2](05-assets.md#52-supported-files)). Any other FLAC file is converted to Dolby Digital without a
question. With **Require LPCM for FLAC** on (below the safeguards above, off at first, for SD and HD), the build stops
instead. Its tip: **Stop if a FLAC file on a timeline audio track would be converted to Dolby Digital. Use a
whole compatible file or clear this option to allow conversion.**

- The file has to be 16 or 24 bits at 48, 96 or 192 kHz, in a speaker layout and at a bit rate Blu-ray LPCM has, and
  to be used whole: not cut, not moved from the start of the timeline, not joined to another clip. Project Check says
  which track is not so before the build ([12.1](12-check.md#121-problems-and-what-to-do))
- A file that turns out to be damaged while it is decoded stops the build too, instead of being converted as far as
  it can be read
- It is about what the sound is stored as on the disc. It does not compare the samples, and it leaves the sound inside
  videos, the sound of menus and slideshows, and DVDs alone

## 16.1 Pop-up Menus

A pop-up menu is a menu that a Blu-ray shows over the playing video without stopping it. The remote's pop-up menu
button brings it up and takes it away; use it, for example, to choose another chapter while watching.

1. Make a menu ([9.1](09-menus.md#91-how-to-create-them)). For a menu that chooses chapters, **Menu ▸ Create Chapter
   Index** does it too ([8.3](08-playlists.md#83-chapter-index)).
2. Select the menu, and in the **Pop-up** tab of the Properties panel turn on **Set as Blu-ray Pop-up Menu**. A menu
   with pages is set with all its pages.
3. In the Properties of the timeline it should pop up over, choose the menu as its **Pop-up Menu**
   ([6.5](06-timelines.md#65-end-action-override-remote-menu)). Only menus set as pop-ups are listed. A pop-up menu that
   no timeline or slideshow chooses does not appear on the disc (the project check warns about it). The pop-up appears wherever the
   title is played from (a chapter, after a pop-up button jumps to a chapter, a resumed title): the player loads it
   before the title plays. It appears over the timeline's chapter playlists too. For a slideshow, choose the menu as its
   **Remote Menu** ([7](07-slideshows.md#7-making-slideshows)).
4. **Background Timeline** and **Background Frame** on the menu's **Pop-up** tab choose the video shown behind the menu
   in the Menu Viewer. The list holds the timelines that chose this menu in step 3. They are for seeing how the menu
   looks over the video, and do not go onto the disc. A menu with pages gets the same video on every page.

![The Pop-up tab of a menu's Properties](../images/en/bluray/popup-tab.png)

![A pop-up menu shown over its background frame (the Menu Viewer)](../images/en/bluray/popup-viewer.png)

To make one from a PSD, **File ▸ Import ▸ Pop-up Menu…** (Shift+Ctrl+K) imports it as a menu that is a pop-up menu
from the start.

Play a title with **File ▸ Preview** and click the **Pop-up Menu** button on the control bar (the grid picture under
the **Title** and **Menu** buttons): the menu appears over the video, and the arrows and Enter choose its buttons
([13.1](13-preview.md#131-project-preview-preview-without-building)). Click it again to take it away. A built Blu-ray
shows it the same way in the Project Preview and the Monitor.

![A pop-up menu brought up over the playing title in the Project Preview](../images/en/bluray/popup-preview.png)

> **Details**
>
> - Elements drawn by the menu (text, images, buttons as designed) appear over the video (the menu background does
>   not).
> - Pop-up menus created from PSD files show only button sets and buttons on pages marked `(#)`. Layers that are not
>   buttons outside these areas (such as a white Background) do not appear.
> - The Menu Viewer also displays only what appears on the disc, over a transparent (checkerboard) background if no
>   background timeline is defined.
> - Pop-up menus with pages (**Menu ▸ Add New Page**) display all pages together, starting from the first page.
> - Buttons to other pages change the page while continuing title playback (up to 254 pages, and up to 254 buttons per
>   page. If exceeded, those buttons behave as usual, leaving the title to go to that page's menu).
> - Pop-up menus are Blu-ray only. In a DVD project, they are ordinary menus shown instead of the video.
> - A timeline from a project made with an earlier version whose **Remote Menu** is a pop-up menu also brings that
>   pop-up up (its **Pop-up Menu** takes over when one is chosen).
