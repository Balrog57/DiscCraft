# 7. Making Slideshows

[Contents](README.md) · Previous: [6. Making Timelines](06-timelines.md#6-making-timelines) · Next: [8. Playlists and Chapter Playlists](08-playlists.md#8-playlists-and-chapter-playlists)

> **In this chapter**
>
> - Create a slideshow from photos
> - Set slide duration, transitions, and audio

Create an empty slideshow with **File ▸ New ▸ Slideshow** (Ctrl+G), then drag images into the Slideshow Viewer. You can
also create one by selecting multiple images and choosing **File ▸ Import ▸ Slideshow…** (Shift+Ctrl+G) (the name is
taken from the first image, and the slide duration defaults to 6 s).

![Slideshow Viewer](../images/en/slideshows/slideshow.png)

| Setting | Description |
|---|---|
| Slide Duration | Default 6 s. Enter using timecode (00;00;06;00 for NTSC). The Properties panel shows **Slides** (how many) and the **Total duration** |
| Scale | Fit / Crop / No Scaling |
| Transition | None / Cross Dissolve / Dip to Black / Wipe (the viewer's **Default transition**). Its length (**Transition duration**) is 0.1–10 s (default 2 s). Can be overridden per slide |
| Manual advance | When on, each slide stays up until advanced via the remote control. The same checkbox in the sheet when a slide is selected stops only that slide. The slide waits on its own picture, and the whole transition to the next slide runs after the viewer goes on |
| Pan & Zoom | Turning on **Pan & Zoom** in the slide's Properties makes the picture move slowly while the slide is up (Pan: None / Pan Left / Pan Right / Pan Up / Pan Down, Zoom: Zoom In / Zoom Out / None). The slideshow's **Random Pan & Zoom** adds motion to all slides that do not have their own settings |
| Create Subtitle | Turns each slide's name and description into subtitles (**Include:** **Name** and **Description** choose which of them goes in). You can choose Highlight (Group), Stroke, and Align for each slide; colors are determined by the slideshow's Color Set |

Reorder slides by dragging them, and delete them with **Edit ▸ Clear** (Delete). Each slide is a chapter on the disc. A
DVD title has at most 99 chapters (a Blu-ray title 999), so in a longer slideshow the slides from the 99th on are all in
the last chapter: they play on one after another, with **Manual advance** too, and only the last slide waits.

Adding audio allows you to match the length: with **Fit Slideshow to Audio Duration** on, every slide is shown for the
same time (a tenth of a second at least), so that the slideshow ends with its audio, and the slides' own durations do not count (drag the circle below the audio list, the pick whip, onto audio in the Project panel to add it). Write the slide's name and description in Properties (if set as subtitles, they also become chapter names on the
disc).
**End Action** and **Override** in Properties are the same as a timeline's
([6.5](06-timelines.md#65-end-action-override-remote-menu)). While a slideshow plays from a DVD, the remote's Menu button
returns to the last menu shown; **Remote Menu** sends it somewhere else. On a Blu-ray, choose a pop-up menu there: it
pops up over the slides ([16.1](16-bluray.md#161-pop-up-menus)). Operations turned off in the disc's
**User Operations** are off in slideshows too, and the slideshow's own **User Operations** add to them.

![Slideshow Properties](../images/en/slideshows/properties-slideshow.png)
