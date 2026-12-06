# Qualify menus in an external player

Use a disc made from synthetic media to compare Project Preview, the authored output and an independent player. Record the exact DiscCraft and player versions, disc format, input kind (folder, ISO or written disc) and the last action you observed.

## Build a small test disc

Create a short clip with a visible clock and an audible tone. For example, with FFmpeg available as a test tool:

```sh
ffmpeg -f lavfi -i "testsrc2=s=1280x720:r=24000/1001:d=18" \
  -f lavfi -i "sine=frequency=880:sample_rate=48000:d=18" \
  -c:v libx264 -pix_fmt yuv420p -c:a ac3 fixture.mkv
```

Import the clip, make a timeline with chapter markers at 0, 6 and 12 seconds, and make the root menu First Play. Give the root menu a Play button and a Chapters button. Link the second button to a chapter menu that has three numbered buttons and a return button. Set the title's end action to the root menu. Use the same project setup for DVD and Blu-ray HDMV.

## Observe each path

1. In Project Preview, start the disc. Use the arrow keys to reach Chapters and check the highlight. Open it with Enter, select Chapter 2, and check that playback starts near 6 seconds.
2. Build the disc folder and ISO. Open each in the external player and repeat those steps. Watch for both the title image and audio after the chapter jump, then let the title finish. Check that the root menu is visible again and the buttons still respond. Note a progress counter or a menu status separately from a rendered picture.
3. For an HDMV pop-up project, open the pop-up during playback, select a chapter or close it, and verify that the expected title continues. Report a player's missing feature as a limitation of that test.
4. For a physical disc, report the hardware model and firmware. Track a successful write, disc readback, and observed playback separately.

## Choosing an external player

PlayCraft 0.3.6 on Windows displayed the menu of a synthetic BurnSmith DVD ISO. Its keyboard focus moved to Chapters, Enter opened the chapter page, and the Chapter 2 command advanced the playback counter to about 7 of 18 seconds. The film and the returning menu showed the player's placeholder, so the complete DVD playback and return test remained open.

The same version displayed the native HDMV menu from the Blu-ray disc **folder**. The keyboard opened Chapters, selected Chapter 2, showed the moving test pattern, and returned to the visible root menu when playback ended. Audio output was not measured in either run. It treated the UDF 2.50 Blu-ray ISO as DVD-Video and failed to open it. A folder opened as Blu-ray with a BD-J menu fell back to the main title. These observations apply to that player version and fixture, and are a guide to selecting an independent player for each qualification run.

Use a separate player for an ISO or menu type that PlayCraft cannot read. Project Preview, successful export, external playback and physical readback each provide their own result.

[PlayCraft 0.3.6 release notes](https://github.com/Arrestis/PlayCraft/releases/tag/v0.3.6)
