English | [日本語](CHANGELOG.ja.md)

# Changelog

What changed in each version of DiscCraft. The files for each system are on [GitHub's releases](https://github.com/mOqOm/DiscCraft/releases).

## 0.1.0-alpha.29 (unreleased)

### Picture quality

- DVDs and 1080i Blu-rays made from 59.94p and 50p video (camera and phone footage) now move as smoothly as the source. Until now every second frame was dropped to fit the disc's frame rate, and the one kept became both fields; now each of the two fields is made from a frame of its own. On four 1080p50 / 59.94p clips, with the fields shown one after the other as a TV does and compared with every frame of the source, VMAF rose at the same bit rate by 7 to 16 points on DVD (11 on average) and by 10 to 23 on 1080i Blu-ray (17 on average). Conversion on an NVIDIA graphics card and the Project Preview do the same. Such video is converted again, and a conversion takes longer (4.8 to 7.4 seconds for a DVD from a 15-second 1080p clip). Film DVDs and video of 29.97p, 25p and 23.976p are unchanged ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- DVDs made from video of 23.976 or 24 frames a second, such as a movie, now move as smoothly as a movie DVD from a shop. With the quality preset left on **Automatic**, one picture in four was put on the disc twice to reach 29.97 a second, so the motion stopped for a moment six times a second. The movie's own frames now go on the disc and the player shows them with 3:2 pull-down, as with the 23.976 presets. A player and a TV that can show 24 frames show the movie's own. At the same size the picture is also slightly better (0.2 to 0.6 in VMAF)
- Slides that pan and zoom are much sharper, and keep moving through the transitions. The photo had been made the size of the disc's frame first and then enlarged by up to 1.12 for every frame, which blurred it; now every frame is made from a picture with up to twice the frame's detail. Compared with frames made straight from the photo's own pixels, the drop in VMAF fell from 13.2 to 4.6 % on a 7 Mbps DVD and from 14.9 to 8.1 % at 4 Mbps (three frames of natural 1080p footage and a landscape), and from 7.7 to 1.4 % on a 12 Mbps 1080p Blu-ray (six smooth 4K pictures), in about half the time. A slide also stood still while it dissolved, dipped or wiped into the next one; it now moves for as long as it is seen. The preview moves the same way, and slideshows with pan and zoom are made again
- Slideshows on a DVD are sharp from the first picture. Their video was coded the plain way, without what titles have gained since, so the first slide sharpened in visible steps over two seconds. They are coded as titles are now: that first picture gains 8–10 dB, and slides that pan and zoom lose a quarter less at 7 Mbps (VMAF, 4.6 → 3.4 % below the photos). Making the video takes about twice as long for still slides, seven times faster than it plays
- Moving menus (a video background, motion buttons or sound) on DVDs and standard-definition Blu-rays look better. They too were coded the plain way, which used only two thirds of the bits it was given. On two clips behind a menu the loss falls from 8.8 to 5.6 % and from 3.5 to 3.2 % (VMAF, compared with the menu as it is drawn)
- Videos in a moving menu move as smoothly as in a title, and are sharper. The background had each stored frame simply made smaller: the two fields of interlaced footage were mixed, and every second frame of 59.94p and 50p footage was left out. Behind a 6 Mbps DVD menu, two clips are 4 to 6 dB (1080i) and 6 to 9 dB (1080p50) closer to the footage. The videos in the buttons, moving or still, no longer show two fields at once either
- Film (23.976 or 24 frames a second) and other progressive footage of another frame rate than the disc's no longer stutters on 1080i and standard-definition Blu-rays, on PAL DVDs and behind moving menus. Whole frames were repeated or left out to make up the number: on an NTSC disc one picture of film in four stayed twice as long as the others, on a PAL one a picture every second, and 29.97p footage lost 5 pictures a second on PAL discs. Now the pictures are shared out over the fields, half a frame at a time: film is shown for three fields and two in turn (3:2 pull-down) on NTSC discs, and on PAL ones for two fields, with a third one every half second. On three 1080p clips, each field compared with the picture of its time, VMAF rose at the same bit rate by 10 points for film on a PAL DVD and by 8 to 15 on 1080i Blu-rays on average. Film on an NTSC DVD was right already. The playing speed does not change. Such videos are converted again
- Interlaced footage of another frame rate than the disc's (50i on an NTSC disc, 59.94i on a PAL one) keeps its smooth motion on DVDs, on 1080i and standard-definition Blu-rays and behind moving menus. It was converted one picture a frame, so about half of the motion was left out. Now each field shows the footage at its own time. On three clips VMAF rose by 9 points on DVD and 12 on 1080i Blu-ray on average at the same bit rate, compared with the footage before it was interlaced. With **Use Frame Blending** two fields are mixed, not two whole frames. Such videos are converted again
- The video behind a moving menu and the videos in its buttons no longer stutter now and then when they come from an MKV or WebM of 30, 60 or 24 frames a second, or from film with 3:2 pull-down (the `.vob` of a film DVD, for example). Each picture is shown at its own time, as in a title; only titles had that before
- A motion button whose video is shorter than the menu repeats it evenly. Some plays were a frame longer or shorter than the others, so the last picture now and then stayed for a frame more. Every play now has the same pictures
- The videos in motion buttons move as smoothly as the titles on DVDs and on 1080i and standard-definition Blu-rays. They had one picture a frame: interlaced and 59.94p / 50p footage lost half of its motion, and film stuttered. Now each of the two fields shows the video at its own time, as behind the menu
- The monitor and the Project Preview show the very pictures the disc does for an MKV or WebM of 30, 60 or 24 frames a second, too. Every 33 seconds, for about half a second, they showed some pictures twice and left others out, playing and frame by frame, though the disc no longer did
- Still menus are much finer, above all photos behind a menu. Every still DVD menu (and standard-definition Blu-ray menu) was coded at one fixed fineness, coarser than a title's pictures, though a menu is what is looked at longest and the disc had room for four times as much. A menu is now coded as finely as the player's buffer holds. On four photos the error falls by 7 to 9 dB (PSNR: 39 to 48 dB), and edges of text are cleaner. HD Blu-ray menus gain 2 to 5 dB
- The colors of subtitles, button highlights and pop-up menus on an HD Blu-ray are the ones chosen. They were written with the color formula of standard definition, so a player showed them shifted: a full red came out as 255, 24, 0. White, black and gray were right
- Photos, video thumbnails, shadows and gradients in the pop-up menus and menu pages of a Blu-ray no longer show bands and false tints. Such a page has 255 colors at most. They are now chosen for the colors most of the picture is made of, and what is missing between them is mixed from neighboring pixels. On a page of six thumbnails the error seen falls by 7 dB
- The buttons and layers of a PSD larger than the disc's picture (a PSD of 1920 x 1080 as a DVD's menu, for example) no longer have jagged edges and broken thin lines. They are made smaller with the same filter as a background picture
- DVDs made from 10-bit interlaced video (1080i H.264 from a professional camera, for example), and Blu-rays of another height, are as sharp as from other 1080i. The step that makes still parts from the lines of both fields worked only on 8-bit video. On three natural clips (10-bit 1080i H.264 to a 7 Mbps DVD) VMAF rose by about 7 points and PSNR by 1.1 to 2.1 dB. Such video is converted again, and a conversion to DVD takes about 1.5 times as long (2.2 to 3.2 seconds for a 2-second clip) ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Discs made from interlaced video that has color on every line (NTSC DV, DVCPRO HD, MPEG-2 and H.264 in 4:2:2) no longer mix the colors of the two fields, or move them half a line towards each other. Moving edges and the borders between colors bled a little. On four natural clips the PSNR of the colors rises by 0.1 to 0.55 dB on a 1080i Blu-ray made from NTSC DV and by 0.1 to 0.45 dB on a DVD. The brightness stays about the same (VMAF never more than 0.05 lower). Such video is converted again; a conversion takes about as long as before ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- The colors of a picture made larger or smaller stay exactly on it. In the video of DVDs and Blu-rays a color sample lies on every second pixel, and DiscCraft took it for one between two pixels: the colors of SD video made HD came out 0.8 pixels to one side, and those of HD video made a DVD 0.3 pixels. On three natural clips the PSNR of the colors rises by 0.04 to 0.36 dB for SD made HD and by up to 0.14 dB for HD made a DVD, at the same speed. Menus, slideshows and other RGB pictures (half a pixel), and the brightness at the borders of colors where the colors are converted between SD and HD, are right too. Discs built before keep their conversions until they are converted again for another reason
- With **Use Maximum Render Quality** turned off, a picture made larger or smaller is no longer darker than the source, nor moved at its sides. All of it came out 1 to 1.5 steps (of 255) too dark, and its sides up to 0.3 pixels too far out, off their colors. On three natural clips made DVDs from 1080p the PSNR of the picture rises by 1.3 to 2.1 dB. Only such conversions are made again; with the setting on, as it is unless you turn it off, nothing changes
- Widescreen films (2.4:1 and 1.85:1, with black bars above and below) are converted in about half the time, and their colors are finer. Where the bars fell on an uneven number of lines, the picture was made in a slow, coarse way: its colors came out up to half a pixel to one side. On two 2.4:1 clips made DVDs, the build takes 5.5 instead of 13.7 and 7.3 instead of 15.0 seconds, and the PSNR of the colors rises by 0.2 to 1.9 dB. The same goes for upright video on a Blu-ray. Video of nearly 16:9, such as 1366 x 768, fills the screen without a thin black line. Conversions made before are still used
- RGB video of 10 to 16 bits (FFV1, uncompressed 10-bit RGB, 16-bit PNG) is no longer cut to 8 bits before it is converted: its colors are rounded once, for the disc, so smooth gradients keep even steps. Where the file says that it is HDR or BT.2020, it is converted as that
- Full-range video of 10 to 16 bits keeps its brightness: bright parts came out up to 0.75 steps (of 255) too bright
- Interlaced ProRes, DNxHD, FFV1, UT Video, HuffYUV and uncompressed video is recognized as interlaced, with the right field first, and keeps its smooth motion on the disc. DiscCraft looked for the fields only in MPEG-2, H.264 and DV, and took the rest for progressive video: a DVD made from 1080i mixed the two fields, and 480i with the bottom field first played its fields in the wrong order. The scan is now read from the video's own frames where they say it (ProRes, FFV1) and otherwise from the MOV, MP4, MKV, MXF or AVI file. On three natural 1080i clips in ProRes made into a 7 Mbps DVD, shown field by field, VMAF rises by 14, 13 and 6 points and the PSNR by 0.9 to 1.3 dB; on two 480i clips with the bottom field first, by 27 and 13 points and 4 dB. The PSNR of a DVD's colors changes by −0.65 to +0.2 dB, to the level of the same pictures in interlaced H.264. A 1080i Blu-ray keeps its brightness, and its colors change by −0.3 to +0.5 dB. Interlaced H.264 in an MP4 or MOV so long that its index is over 4 MB is recognized too. Such video is converted again, and its conversion takes longer (1080i into a DVD about twice as long). A DNxHD `.mov` that does not say it in its header is still taken for progressive ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Progressive video in a MOV, MP4, MKV, MXF or AVI is no longer taken for interlaced video now and then. DiscCraft looked for MPEG-2 and H.264 headers anywhere in the first and last 4 MB of every file, and the compressed pictures of another format (FFV1, HEVC and others) can hold the same bytes by chance; the video was then scaled and coded as two separate fields. Now the format of the file's video track decides what is read. On three natural 1080p clips in FFV1, all of which were mistaken, VMAF rises by 12, 14 and 9 points on a 7 Mbps DVD and the PSNR by 3.5 to 5.1 dB. Files that were mistaken are converted again ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Video narrower than the screen is no longer squeezed on a DVD or a standard-definition Blu-ray: portrait video from a phone, square video, 4:3 video in a 16:9 title, and sizes a hair narrower than 16:9, such as 848 x 480. Such a picture was only two thirds as wide as it should be (four fifths on a PAL disc), while the monitor and the preview showed it right. Only such video is converted again. HD Blu-rays and slideshows were right
- H.264 video that is to be shown turned, such as that of a phone held upright, is turned on an HD Blu-ray whose format it fits. It went on the disc as it is, lying on its side or upside down. The **Blu-ray Transcode Status** of such a video says why it is transcoded. An MKV to be shown upside down also came out the wrong way up when the graphics card converted it, and one on its side was listed with its width and height swapped
- Video that its file says is shown mirrored, as a phone's front camera may write it, is mirrored in the monitor and on the disc, turned as well or not. It was shown the way it is stored, so writing ran backwards, and H.264 that fits an HD Blu-ray went on the disc that way. The **Blu-ray Transcode Status** of such a video says why it is transcoded
- Interlaced H.264 whose headers contradict each other about the order of the two fields now plays them in the right order. Files that ffmpeg makes with x264 from video whose bottom field comes first (NTSC DV, for example) often say "bottom field first" in one place and "top field first" in another. DiscCraft went by the second, and everything that moves jerked back and forth on the disc. Other files say the same two things and the second is right, and players differ too, so DiscCraft now looks at the pictures: fields that follow each other in time are the most alike. On three natural clips, shown field by field as a TV does, VMAF rises by 17 to 42 points on a 7 Mbps DVD made from 1080i or 480i, and by 33 to 61 points on a 1080i Blu-ray. Only files whose order changes are converted again ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- DVDs made from HD video are a little sharper: where a progressive picture is made less than half its size (1080p to a DVD's 720 x 480), the filter that scales it down now lets through a little more of the detail the DVD can hold. On seven natural clips made DVDs from 1080p (one pass, scaled back up and compared with the source), VMAF rose by 0.41 points on average at 4 Mbps and by 0.76 at 7 Mbps (at most 1.08 and 1.59; one clip 0.05 lower at 4 Mbps), and PSNR by about 0.1 dB. Interlaced video made a DVD with its fields kept (1080i) and smaller reductions (1080p to 720p) are scaled as before, as they did not gain ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- MPEG-2 one-pass VBR (the default rate mode, on DVDs and MPEG-2 Blu-rays) now forecasts the pictures still to come as the I, P and B pictures the look-ahead will make them, and guesses the first pictures' costs from the clip's first frames. It no longer spends too much in the first seconds of a scene in motion and too little later. The gap to two-pass fell from 0.34 to 0.13 points on average (on one Blu-ray clip the drop from the source went from −16.3 % to −14.5 %). Encoding takes as long as before; two-pass and CBR are unchanged ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- MPEG-2 transcodes (DVD and MPEG-2 Blu-ray) start a new GOP (an I picture) where the scene changes. Until now GOPs started at a fixed interval, and the first pictures of a new scene were predicted from the scene before, which wasted bits. On a clip whose scene changes every 4 seconds VMAF rose by 0.02 to 0.13 on DVD (about 0.1 in the 12 pictures after each change) and by 0.09 to 0.14 on MPEG-2 Blu-ray, at a slightly lower bit rate. Clips without scene changes give the same output as before; a conversion takes about 2 % longer ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- Blu-rays converted to MPEG-2, and DVDs made from video (29.97 or 25 frames a second), look better at the same bit rate. The I pictures, which the other pictures are made from and which take the most bits, are now as far apart as the formats allow. On a Blu-ray one comes a little under every second instead of every half second: VMAF rose by 0.56 (18 Mbps) and 0.25 (28 Mbps) on average over seven natural 1080p clips, and by 0.37 and 0.32 on a 1080i one. On a DVD one comes every 18 pictures instead of 15 (NTSC) or every 15 instead of 12 (PAL): VMAF rose by 0.1 to 0.2 for NTSC and by 0.05 for PAL. Chapters still start on an I picture of their own. Film DVDs and H.264 Blu-rays are unchanged
- MPEG-2 (DVD and MPEG-2 Blu-ray) codes the average brightness of each block finer than 8 bits (with 9 or 10 bits) in pictures it quantises finely (smooth footage at a sufficient bit rate). On footage such as mist or gentle gradients VMAF rises by up to 0.1 and PSNR by up to 0.3 dB. Footage full of fine detail gives the same output as before ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- MPEG-2 (DVD and MPEG-2 Blu-ray) spends its bits where they are seen longest. The encoder now looks 12 frames ahead: the parts of a picture that the next ones are made from (what stands still, what the camera pans over) are coded finer, and those that are gone a moment later (running water, what something is about to cover) coarser. At the same bit rate, over seven natural clips, VMAF rises by 0.19 points on a 4 Mbps DVD and by 0.31 on an 18 Mbps 1080p Blu-ray on average, by up to 0.7 and 1.1 where the camera pans slowly, and PSNR by up to 0.4 dB. Converting takes about 3 % longer ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- MPEG-2 one-pass VBR (DVD and MPEG-2 Blu-ray) keeps what its look over the whole clip saw in the transcode cache, so a conversion at only another bit rate (when an added title changes the Automatic rate, for example) does not decode the source a second time. Such a conversion is about 33 % faster for a DVD from HD footage, about 27 % from SD footage, and about 24 % for an MPEG-2 Blu-ray, and its output is the same, byte for byte ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- Blu-ray H.264 one-pass VBR (the default rate mode, when the processor converts) now looks quickly over the whole clip first, as MPEG-2 does, so it knows how hard the pictures still to come are. At 8 Mbps the drop from the source is about 1 point smaller (−9.4 % to −8.7 %; on a clip joining two scenes −10.3 % to −9.4 %); at 25 Mbps it hardly changes. Encoding takes about 15 % longer. Two-pass, CBR and conversion on the graphics card are unchanged ([#71](https://github.com/mOqOm/DiscCraft/issues/71))
- Blu-ray H.264 one-pass VBR (when the processor converts) may now spend more than the maximum bit rate on a busy scene for as long as the player's buffer lasts, and less on the calmer scenes around it. Until now its plan held every second to 0.9 of the maximum rate. At 8 Mbps, on a clip joining six scenes, VMAF rose by 0.43 points (the drop from the source went from −16.6 % to −16.2 %) and the bit rate came closer to its target (7.76 to 7.90 Mbps). The six clips it was joined from changed by 0.05 points or less, and 720p at 4 Mbps did not change at all ([#71](https://github.com/mOqOm/DiscCraft/issues/71))

### Reading video

- The picture and the sound of an MPEG program or transport stream (`.mpg`, `.mod`, `.vob`, `.ts`, `.mts` and the like) cut out of a longer recording no longer drift two frames apart. Such a file often starts with an I picture followed by B pictures shown before it, which need the cut-off part and cannot be shown. Parts of DiscCraft started at those B pictures and other parts at the I picture: Dolby Digital kept as it is came 67 ms late against a converted picture, and sound DiscCraft converts (MP2 and others) 65 ms early against H.264 kept as it is on a Blu-ray. Now everything starts at the earliest time, the first picture shown up to its own. A JVC camcorder's recording went from 67 ms to 0 ms. Only such files are converted again in an existing project ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- The same goes for a transport stream that starts in the middle of a GOP, as a broadcast recording does: its sound was up to 86 ms early against a converted picture, depending on where the recording started, and now stays within half a Dolby Digital frame (16 ms) of it when kept as it is, and within 2 ms when converted ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- MPEG-2 cut out of a longer recording at an open GOP (an HDV camcorder's capture, a JVC camcorder's `.mod`, a recorder's file) goes onto the disc as it is when it fits: HD onto a Blu-ray, DVD-compliant video onto a DVD, from a transport stream, a program stream or an `.m2v`. Before, HD was converted whole for the few pictures at its start that cannot be shown, and a compliant `.mpg` or `.m2v` stopped the build with “first picture must be an I picture in a closed GOP”. Those pictures (usually two) now repeat the first one that can be shown, and every other picture is the recording's own, to the bit: all 495 of a JVC camcorder's recording ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- An MPEG-2 recording that starts in the middle of a GOP (a tuner's or a recorder's, a file split by its size) goes onto the disc as it is too when it fits: DVD-compliant video onto a DVD, HD onto a Blu-ray, from a transport or a program stream. Before, all of it was converted for the half second or so at its start that cannot be shown (and an `.mpg` could stop the build with “stream must start with sequence header”). Now the first picture that can be shown stays on screen for that time, everything after it is the recording's own to the bit, and the sound keeps its place. An `.m2v` that starts in the middle of a GOP, which has no times, is converted; it could stop the build before ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- An H.264 recording that starts in the middle of a GOP (a tuner's, or a file a camcorder split by its size) goes onto a Blu-ray as it is too when it fits, even one without a single IDR picture. Before, all of it was converted for the half second or so at its start that cannot be shown. Now the first picture that can be shown stays on screen for that time, and every picture from there on is the recording's, bit for bit. The pictures were checked one by one on cut test recordings and a camcorder's. On test recordings with flashes and beeps, picture and sound stay within 20 ms of each other. An MP4, MOV or Matroska file whose picture starts after its sound (one cut without conversion, for example) goes on as it is in the same way, up to a second. Later ones, and an MP4 whose edit starts it in the middle of a GOP, are converted ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A clip of H.264 that goes onto a Blu-ray as it is can start at any I picture that opens a GOP, not only at an IDR picture. Recordings of camcorders and broadcasts often have one IDR picture, at their start, so a clip could not start anywhere else. Now its in point snaps to the nearest start of a GOP, about every half second, and the clip goes on without converting. Its pictures are the recording's, bit for bit, wherever it starts. This was checked with clips starting at one GOP after another, in the recordings of a camcorder that codes each frame as two fields and in test recordings coded in many ways ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A clip of a transport stream that goes onto a DVD as it is can be trimmed. DiscCraft refused it (“the video's GOPs cannot be read, so it cannot be trimmed”), and chapters in it did not snap to its GOPs ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A DVD with an MPEG-2 clip whose beginning was trimmed to an open GOP no longer stops with “first picture must be an I picture in a closed GOP”. That is most recordings with B pictures ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- 1080i H.264 whose frames are coded as two field pictures, as many AVCHD camcorders record it (and as Encore's and DiscCraft's own 1080i Blu-rays have it), is read in frames. DiscCraft counted each field as a picture: a 50i recording's clip was twice as long as it is and played at half speed, a 59.94i one's 2.4 times as long, while its sound was right. Such a recording now also goes onto a Blu-ray as it is when it fits, every picture the same to the bit and with a place to jump to at every GOP (a Canon recording of 24 seconds is on the disc in a second; its conversion had not finished after 110 seconds). Such clips in a project made before get their right length when it is opened; in and out points and chapters set on them before are at the old, wrong times ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- An MPEG-2 video stream (`.m2v`) of 23.976 or 59.94 frames a second is shown and converted with its pictures at their own times. DiscCraft rounded the length of a frame: a 23.976 one was a picture behind from its second picture on and 0.24 seconds behind after an hour, a 59.94 one 1.2 seconds ahead after an hour. Its sound file was right, so the two drifted apart. Streams that go onto the disc as they are were not affected, nor were 25 and 29.97. Such streams are converted again in an existing project
- H.264 in a transport stream with only one IDR picture, or none, opens and is jumped through quickly. Many AVCHD camcorders and broadcasts begin their other GOPs with a plain I picture, where a player can start too, but DiscCraft started at IDR pictures only: a recording cut out of the middle of such a one was refused with “no random-access picture”, and a jump into a long one was decoded from its beginning. In a Canon recording of 24 seconds a jump to its end took about a second, and longer the longer the recording; now it takes 0.05 seconds or less wherever it goes. The pictures are the same as before, to the bit. Where packets were lost the pictures around the damage are shown instead of an error ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Sound taken out of a transport stream that starts in the middle of a recording started up to 0.15 seconds too early, so that it was heard late, when several sound frames share a packet (as ffmpeg writes them) ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Recordings joined end to end in one transport stream (camcorder files put together with `copy /b`, a tape captured over several takes) play one after the other, each with its own sound. The clock starts again in the middle of such a file, and DiscCraft placed the pictures by it: three recordings of 7, 8 and 7 seconds became one of 8 with their pictures mixed. Now they are 22 seconds long, with picture and sound within 13 ms of each other (21 ms or less with ten recordings). Recordings made the same way go onto the disc as they are when they fit, the sound included; otherwise they are converted. Until the first picture that can be shown of a recording cut in the middle of a GOP, a conversion holds the picture before it, and a recording that goes on as it is holds that first picture. Such clips in a project made before are right when it is opened, but in and out points and chapters set on them are at the old times. Joined program streams (`.mpg` / `.vob`) are right in the same way ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Recordings that end in the middle of a picture (a file split by its size, a copy or a recording that stopped) no longer stop the build. The last picture, cut short, could not be decoded ("CABAC read past end of slice data"), and with MPEG-2 that goes onto the disc as it is, a damaged picture was on the disc. Now the recording is used up to its last whole picture, and goes onto the disc as it is when it fits. MPEG-2 cut in the bottom row of a picture is noticed too ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Recordings joined end to end in one transport stream or `.mpg` go onto the disc as they are, wherever they were cut. Until now they did only when each of them started at the head of a GOP. Broadcast recordings start in the middle of a GOP and of a packet, so joined ones were converted as a whole (an `.mpg` stopped the build). Damaged pictures and damaged Dolby Digital frames mixed up at a joint are left out, and every picture of each recording that can be shown is the recording's own, bit for bit. Checked picture by picture with 15 kinds of H.264 and MPEG-2 recordings, cut and joined in more than 250 ways. A joint is found even where the times of one recording's end and the next one's start overlap by a single frame. With four recordings joined, picture and sound stayed within 30 ms of each other ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- So do recordings made in different ways and joined in one file: by two cameras, or before and after a setting was changed. All of such a file was converted when the headers of the recordings differed in anything, a bit rate or the number of reference pictures, for example, though a disc takes each of them. Now their pictures only have to be of the same size, shape, frame rate and scanning, and each recording has to fit the disc by itself ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- And so do recordings joined in one file whose encoders keep a different number of B pictures. Where the second one of them needed more, the whole file was converted
- Clips joined into one transport stream or `.mpg` by copying them (with ffmpeg's `concat`, for example) keep picture and sound together. Where the sound of a clip ends a little after its picture, the next clip starts up to a frame late. DiscCraft spread the H.264 and HEVC pictures of such a file evenly over its whole length, so they moved away from their sound with every clip: after 20 clips of 2.5 seconds, the sound was 0.24 seconds late. Now every picture is shown at its own time. MPEG-2 was off in the same way where a clip starts on the last picture of the one before it. What was converted from such a file is converted again
- The same goes for recordings that a DVD or a standard-definition Blu-ray takes as they are. Their pictures went on the disc one right after the other, but the sound, the chapters and the subtitles kept the file's own times: after twelve clips joined by copying the sound was 0.08 seconds late, and after a recording had been paused, or had lost packets, everything was late by as long as that took. Now the disc shows what the timeline and the Monitor show: the last picture stays until the recording goes on, and the sound, the chapters and the subtitles are where they are on the timeline. The video is still copied, not converted, and so is Dolby Digital sound, with silence for as long as the recording was paused (it was converted when that was more than a tenth of a second). A paused `.mpg` on the timeline was as long as its pictures alone; now it is as long as the recording took, and in a project made before, what comes after it moves along
- Interlaced clips joined by copying move evenly on a progressive Blu-ray and in the monitor, too. After such a joint, the field shown could be up to half a frame from its time
- A Matroska file of clips joined by copying is converted the same way each time. Two of its pictures can have the same time where one clip joins the next, and which of them went on the disc was left to chance, with slightly different video after it
- Video whose pictures change on the way is shown right to its end: a broadcast that goes from 4:3 to 16:9 or from HD to SD, or files joined without converting them. DiscCraft decided by the first pictures that such a file fits the disc and put it on as it is. On a DVD, the pictures after the change were shown in the wrong shape, or the build stopped (“video size 1920x1080 is not a DVD size”), and an HD Blu-ray had pictures of another size in the middle of a title. Now the video is converted, each picture in its own shape, and pointing at the **Blu-ray Transcode Status** says why. A clip trimmed to the part before the change goes onto the disc as it is ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A recording of one program of a broadcast that still lists all of the broadcast's programs, as some recorders and tuners store it, opens when the program in it is not the first one listed. DiscCraft read only the first one and found neither picture nor sound ("no video or audio streams"). Now it reads the first one whose video or sound is in the file ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- The picture and the sound of a transport stream whose PES headers (the times before each picture) go on in the next packet are read whole. Such pictures and sound frames were read shifted by a few bytes, with the same number missing at their end
- Dolby Digital that goes onto the disc as it is stays with the picture where packets were lost. Before, all the sound after a lost frame came that much early. Up to three lost frames (0.1 seconds) are now filled with the one before them; a longer gap is silent, and the sound is converted for it ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Dolby Digital in an `.mpg` that ffmpeg makes by default (an MPEG-1 program stream) no longer stutters when it goes onto the disc as it is. The times in such a file are up to 56 ms beside the sound, now early, now late, and DiscCraft left out or repeated up to ten frames of 32 ms a second to follow them. Now it does so only where the sound is really off for a second, as after lost packets
- The sound of such files no longer stutters when it is converted either: beside another clip on the same timeline, in another format, in the monitor and in the Project Preview. The same goes for MPEG audio and AAC in program and transport streams whose times are beside the sound. Only such files are converted again
- A recording with pictures missing in the middle (packets a broadcast's receiver lost, a tape's dropout, a pause while its clock ran on) is read at its own frame rate, with each picture at its time. DiscCraft counted the pictures over the whole time: with 4 seconds missing from 19, a 50 fps recording was one of 39.5 fps, and its H.264 pictures were up to 2.4 seconds beside the sound. Now they are within 15 ms of it, the last picture held over the gap. H.264 and HEVC with lost packets no longer stop the build (“mb_qp_delta … out of range”, for example): the damaged pictures are passed over and the one before them is held. A clip with more than a few pictures missing is converted for a Blu-ray, and its properties say why ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- 1080i H.264 with each field in a sample of its own, as ffmpeg copies an AVCHD camcorder's recording to an MP4, MOV or Matroska file (`-c copy`), is read in frames, as the recording itself is. DiscCraft counted the fields of such an MP4 as pictures (50 fps for a 50i recording), converted it for a Blu-ray and decoded the file from its beginning for every picture: the conversion of a Canon recording of 24 seconds had not finished after five minutes. Now it goes onto a 1080i Blu-ray as it is in three seconds, every picture the same to the bit, and its conversion to 720p takes 39 seconds ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- The picture and the sound of an MP4, MOV or Matroska file whose pictures start later than its sound, or in the middle of a group of pictures (a part cut out of a recording without converting it, `ffmpeg -ss … -c copy`, for example), stay together on a Blu-ray. Converted on the graphics card, the pictures were as much too early as they start late (a second for a second; 0.5 seconds in a part cut half a second into a group of pictures); so were those of a Matroska file that went onto the disc as it is. Now both are as the processor's conversion and the preview have them. The properties of one that cannot go onto the disc as it is say why. Blu-ray conversions of such files are made again
- The last two or three pictures (about 0.1 seconds) of an MP4 without an edit list, a fragmented recording for example, are no longer left out. With B pictures, the picture of such a file starts a little after its sound and ends as much later, but DiscCraft counted only how long the pictures are together. Clips of such files are that much longer now. In a project saved before, one that another clip follows gets an out point where it used to end, so that everything behind it stays where you put it; drag its end out to have its last pictures too
- Subtitles and chapters in a Matroska or MP4 file whose times do not start at 0 are shown at their pictures. They were as late as the file's first time (5 seconds in a file that starts at 5 seconds), and subtitles before the first picture made such a Matroska file that much longer. The pictures of a Matroska file that DiscCraft reads by itself (FFV1, for example) with AAC or Opus sound are no longer about 21 ms late
- H.264 cut out of a longer file in the middle of a group of pictures, without converting it, to an MP4 or MOV (`ffmpeg -ss … -c copy`, for example), goes onto a Blu-ray as it is when it fits. Such a file keeps the pictures before the cut and hides them, and DiscCraft converted all of it for them. Now only the pictures from the cut to the start of the next group are converted (0.3 to 2.6 seconds in the test files), and every picture after them is the file's own, bit for bit. Picture and sound stay together as before. With **Keep source video** on, such a file is still refused ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A clip that goes onto a Blu-ray as it is keeps its last pictures when it ends in front of an open GOP (H.264 and MPEG-2). Its out point was on that GOP's I picture, and the pictures shown just before it (usually two, up to seven), which cannot be decoded without it, were left out: the picture before them stayed on screen, and the pictures of the title's next clips came that much ahead of their sound. Now the out point snaps to the first of those pictures, and the clip has every picture up to there, as the recording has it. In a project trimmed before, those pictures are converted, and the rest goes on as it is (with **Keep source video** on, they are still left out). And the in point of an HD MPEG-2 `.m2v` or `.mpg` file snaps to where the clip can start without being converted: in front of an open GOP it was a few frames too early, and the whole clip was converted ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- A clip that goes onto the disc as it is can be cut in two at an open GOP without losing a picture. The pictures such a GOP shows before its I picture (usually two, up to seven) need both the GOP before and the one after, so with the two parts side by side neither had them: about 0.1 seconds were missing on a Blu-ray (H.264 and MPEG-2), and on a DVD the I picture stood still for them. Two clips that follow each other in the same file now go onto the disc in one piece, and a clip's point snaps to where the clip of the same file beside it is cut. A project trimmed before gets the pictures back when one of the two points is moved onto the other ([#68](https://github.com/mOqOm/DiscCraft/issues/68))
- Video in QuickTime Animation (`.mov`, often a title or an effect made in After Effects), HuffYUV and UT Video (`.avi`, `.mkv` and `.mov`: captured tapes and video exported without loss) shows its picture and goes onto discs. Such a file was imported with its length and sound, but stayed black. Read are Animation of 256 and more colors and of greys, HuffYUV version 2 and 8-bit UT Video ([#82](https://github.com/mOqOm/DiscCraft/issues/82))
- Chapters on an MP4, MOV, MKV or AVI now always go where they are put. In a few such files (one of 800 made with ffmpeg) DiscCraft took the compressed data for a bare MPEG-2 stream: a chapter set at 2 seconds could land at 15, the next one was refused ("there is already a chapter at this GOP"), and on a Blu-ray the clip got a wrong length. Only a file that begins as an MPEG-2 stream is now read as one
- MPEG-2 files of film with 3:2 pull-down (the `.vob` files of a film DVD, and `.mpg` and `.m2v` files like them) are as long on the timeline as they play. They were counted by their pictures, four of which are shown for five frames: a 20-second file took 16 seconds of the timeline, so the picture of the clip after it was 4 seconds away from its sound, a trimmed clip showed a scene up to a second away from the one chosen, and chapters went to other places. On a Blu-ray, MPEG-2 of 59.94 frames a second was twice as long as it plays, and a 25-frame file on an NTSC disc a sixth too short. Projects with such files have the right length when they are opened; check the trims of their clips, which were set on the old count
- High-resolution Apple Lossless and FLAC sound (96 or 192 kHz) in an M4A, MP4 or MOV file no longer turns into noise or silence. The field where these files write the sample rate holds no more than 65535 Hz, and DiscCraft believed the wrong number in it. Conversions of such files are made again
- The sound of old digital cameras (AVI and MOV) and of voice recorders and telephone recordings (WAV) is read: G.711 µ-law and A-law, IMA ADPCM and Microsoft ADPCM. A video with such sound stopped the conversion with an error, and a sound file could not be opened. MP3 in a WAV file and Apple Lossless in an MKV are read too
- CAF files (`.caf`, sound from a Mac or an iPhone) can be imported. They can hold PCM, AAC, MP3, Apple Lossless, G.711 or IMA ADPCM
- Sound files in Wave64 (`.w64`), BW64 and `.au` / `.snd` can be imported, and so can AIFF-C with IMA ADPCM (`.aifc`), RF64 with G.711 or ADPCM, and a WAV file that holds Dolby Digital. They could not be read
- Sound of 2.1, 4.0, quad, 4.1, 6.0 and 7.0 comes out of the right speakers, on the disc and in the monitor. DiscCraft went by the number of channels alone: the LFE of a 2.1 sound was mixed into both sides as if it were the center (and the fronts became 4.6 dB quieter), the back right of a quad sound was lost and its back left came out of both sides, and the back center of 6.0 went into the LFE. Now the speakers the file names are used (the channel mask of a WAV or a FLAC, for example). The common layouts (mono, stereo, 3.0, 5.0, 5.1, 6.1 and 7.1) were right and are not converted again
- AAC sound that lists its channels instead of giving a layout's number is no longer silent or in the wrong speakers. In a transport stream it was silent: a broadcast with two languages (one in each side), for example, or 5.1 from some programs. In MP4, MKV and `.aac` files of 6.0, 6.1, 7.0 and some 7.1, the center came out of the left and the left out of the right, and the LFE of 2.1 was mixed into both sides. Only such files are converted again
- A recording whose sound changes its channels on the way (a program in stereo, then one in 5.1 or in two languages) is heard right to its end where it is converted, in the monitor and in the Project Preview. Only the first kind of sound was read: of AAC, the rest was silent; of Dolby Digital, 5.1 after stereo lost its center and surrounds, and stereo after 5.1 had its right side in the center, the LFE and the surrounds. Only such files are converted again
- The same goes for such a recording in an MP4, MOV or MKV file (a broadcast put into one without converting it, for example), and for MPEG audio that goes from mono to stereo or back, in any file. Of Dolby Digital in an MP4 or MKV, 5.1 after stereo was heard from the left and right alone, and stereo after 5.1 had its right side in the center, the LFE and the surrounds. Of MPEG audio, stereo after mono was heard from its left channel on both sides, and mono after stereo came out of the left only. Only such files are converted again
- An HD Blu-ray with much LPCM sound (5.1 at 24 bits and 96 kHz, for example) can be built. A 1080i disc of it stopped with "late packets": the video was given all of the stream that the sound left, without room for the packets themselves
- A sound file that fits exactly between two clips of an audio track can be added there. When its length was rounded up to a frame more than the room (Dolby Digital files are a multiple of 32 ms long, not of a frame), it was refused as lying over the next clip; less than one frame too much is now left out
- An AVI or Ogg video whose sound runs on after its picture is as long as its picture on the timeline, as with other files. It had been as long as its sound, with the last picture held to the end, so a clip joined behind it came late. In a project made before, what is behind such a clip moves up to it when the project is opened, and a chapter placed in the held picture goes
- The second and later pieces of a slideshow's music are heard, and **Loop Audio** repeats them. Only the first piece was played, once, and the rest of the show was silent, whatever the files were. Such slideshows are made again. In the monitor and the Project Preview, the next clip of an audio track is heard after a clip that plays to the end of its file; it stayed silent there, though not on the disc
- A 5.1 `.eac3` file, and a 5.1 `.ac3` file that shares an audio track with files of other kinds, stay 5.1 on the disc. They became stereo, with the center and the surrounds in the two fronts. The 5.1 sound of a recording that is read past damage or joins is kept the same way
- A slideshow with **Fit Slideshow to Audio Duration** on can be built with music files. The build stopped with "input has no video stream" for an MP3, a WAV or any other file of sound alone. The last slide's subtitle stays until the end of the stretched slide (it went away after the slide's own length). The time the music adds is counted in the room left on the disc, and the lengths and positions in the Project panel, the slideshow viewer and the Properties panel are those the disc plays
- The DTS sound in a video (MKV, MP4, MOV, `.vob`, `.mpg`, `.ts`, `.m2ts`) goes onto DVDs and Blu-rays as it is, in step with the picture. Until now it was left out, and only `.dts` files could be used. The timeline gets an audio track of it, as of any other sound; of DTS-HD, the core is taken. It has to be at 48 kHz and at most 1509.75 kbps. DiscCraft still cannot play DTS or convert it to Dolby Digital, and says so when such a video or track is chosen
- DTS on an audio track, from a video or a `.dts` file, can be moved, trimmed and followed by other clips of the same kind of DTS. All of that was refused. It is cut between its frames, 10.7 ms apart, and is not converted
- Films with Dolby TrueHD sound in an `.m2ts` or `.ts` file have their sound. Such a film, as it is copied out of a Blu-ray, carries the same sound in Dolby Digital beside the TrueHD, for players that cannot read the latter. DiscCraft now takes it, as **Import from Blu-ray** does: it plays in the monitor, and goes onto the disc as it is where the disc allows its bit rate. Before, the build of an `.m2ts` stopped with an error, and the disc of a `.ts` was silent
- DTS and Dolby Digital sound inside a WAV (a ripped DTS music CD, a recorded S/PDIF output) is recognized, as is a `.dts` file written in 14-bit words or with its bytes swapped. DTS at 48 kHz goes onto the disc as it is, and Dolby Digital too, or is converted. DTS at 44.1 kHz, as on a CD, cannot go on a disc: DiscCraft now says so. Before, such a file was taken for plain samples, and the disc had loud noise
- `.dtshd` and `.dtsma` files can be imported. Their core, plain DTS, goes onto the disc as it is
- Flash Video (`.flv`) with H.264 video and AAC or MP3 sound can be imported: recordings of OBS and other recorders, and old downloads. A recording that was cut off plays up to there. The older videos of the format (Sorenson H.263, On2 VP6, Screen Video) are refused by name, and other sound (Nellymoser, Speex) is named and left out
- The mono sound tracks of a MOV, one for each channel as professional cameras and editing programs write them, are heard in pairs: the first two are the left and the right side of one stereo audio track, and so are the next two. Before, each became an audio track of its own, and the disc had one side only. Tracks in different languages or of different lengths, and compressed ones, stay apart
- The Timeline Viewer adds **(Stream 2)** to an audio clip only when the clip plays that stream. A logo with one sound in front of a film in two languages said it on the second track, where it plays its only one; the film after it did not say it
- The subtitle tracks of a video that its timeline does not get are named in the status bar, with their language and why: DiscCraft cannot read them (the ARIB captions of a Japanese TV recording, the DVB subtitles and teletext of a European one, WebVTT and TTML in an MP4, closed captions in a MOV), they are empty or damaged, or the timeline has 32 already. They were left out without a word. For commands, they are in `subtitlesLeftOut` of the answer
- When a video is put behind another on a timeline, all of its sound tracks go on, not the first alone. With films in two languages, the second language was silent from the join on, in the Monitor and on the disc. A video with fewer sound tracks plays its first on the others, and one with more gets a new track. Join such videos again to have their sound (delete the clips behind the first one and append them)
- A file of sound alone in a container made for video can be used as sound: an "audio only" download in a `.webm` or an `.mp4`, a voice recording in a `.3gp` or a `.mov`, radio recorded from television in a `.ts`. It was imported as a video, which no timeline could be made of, and audio tracks, menus and slideshows refused it. Import such a file again. Audiobooks (`.m4b`) can be chosen too
- **File ▸ Import ▸ Timeline…** lists every kind of video file DiscCraft reads: the `.mts` and `.m2t` files of AVCHD and HDV camcorders, `.webm`, `.ogv`, `.3gp` and `.3g2` were missing. Both import dialogs now list the `.mod` and `.tod` files of hard disk camcorders, the `.vro` files of DVD recorders, and `.mpe`, `.m2p`, `.mpv`, `.qt` and `.f4v`
- **Fit Slideshow to Audio Duration** shows every slide for the same time, as Encore does. Slides of different durations were stretched or shrunk in proportion. Only such slideshows are made again
- A slideshow can have more than 99 slides (up to 2,000), as in Encore. Importing 100 photos or more as a slideshow was refused. Each slide is a chapter of its own, up to the 99 a DVD title can have (999 on a Blu-ray); the slides after that are in the last chapter, where they play on one after another with **Manual advance**, too
- A slideshow fitted to a sound that is too short for its slides can be built: each is shown for a tenth of a second. The build stopped with "chapters 2 and 3 fall in the same GOP"

### Pictures

- Photos are shown in the colors their files say. An iPhone's photos (Display P3), those of a camera set to Adobe RGB and pictures saved by Photoshop came out duller on the disc than in any picture viewer, because their numbers were taken for sRGB's: an Adobe RGB red of 200, 40, 40 stayed that, where it is 233, 35, 35 in sRGB. Color profiles are now read from JPEG, PNG, TIFF and WebP files and from RGB Photoshop documents, and a camera's Adobe RGB JPEG without a profile is known by its Exif data. Slideshows with such pictures are made again
- PNG pictures that note their colors in numbers instead of a profile (a gamma, the primaries, or a video's color codes) are shown as web browsers show them. DiscCraft read only profiles in PNG files, so such a picture came out too dark, too light or too dull: a red of 200, 40, 40 from an old Mac, whose gamma is 1.8, is 210, 53, 53. Only menus and slideshows with such pictures are made again
- A CMYK picture without a profile had other colors in a slideshow than in a menu (its red was 235, 51, 51 in one and 212, 68, 42 in the other). Both now show it as print on coated paper
- HEIC and AVIF pictures (an iPhone's photos, for one) can be imported, with their color profile and rotation. The 4:2:2 `.hif` files of some cameras and files that hold a burst of pictures are still refused
- WebP, GIF, TGA and `.jpe` pictures are in the lists of the import windows and can be dropped on the window. DiscCraft could read them, but did not offer them. A GIF's first picture is used
- Grayscale and 16-bit PNG pictures can be used as a menu's image layers; they were refused
- Panoramas and large scans can be used in menus. A picture longer than 8,192 pixels on one side was refused as a background, a button or an image layer, though a slideshow took it. JPEG, PNG and TIFF pictures may have up to 65,535 pixels each way and 640 megapixels, other kinds 200 megapixels. Large photos are made smaller while they are read, so a menu with one of 48 megapixels takes 0.4 GB of memory instead of 1.3 GB, and looks the same
- Photos of more than 179 megapixels (134 with an alpha channel) can be slides; the build stopped at them with "Memory limit exceeded". Slideshows of large photos need a small part of the memory: twelve slides of 48 megapixels took 2.7 GB and take 0.1 GB (as TIFF or WebP files 0.7 GB, as HEIC 1.5 GB: those are read whole, two at a time)
- Importing many photos no longer fills the memory. All of them were read at once, though an import does not need it. Their thumbnails are made two at a time, from photos read at a small size, and are kept for the next time the project is opened. A thumbnail or a slide in the preview could stay empty when the photo was not read yet
- TIFF pictures with a color palette or in Lab colors can be slides and titles, too. Only menus took them
- A photo placed on a menu keeps its shape. From the Project panel, every photo took the shape of the screen, so an upright one was pulled wide. From the Library, and dropped on a replacement layer, it was 19 % too wide on a 16:9 NTSC DVD menu, 42 % on a PAL one and 11 % too narrow on a 4:3 NTSC one, because the pixels of a DVD are not square. Photos already on a menu stay as they are
- PNG pictures that are stored turned (with an Exif orientation) are upright in menus, as they were in slideshows

### Building

- Sound that ends before its video no longer takes room on the disc that it does not use. PCM (a WAV), sound that is converted and tracks of several clips were counted to the end of the title, so the video got a lower bit rate than it could have, and a small disc could be refused as too full. With a 13-second 5.1 WAV under a title of 128 seconds the disc was estimated at 177 MB and came out at 91 MB; now the video gets the room
- A small change to the menus, the subtitles or the ROM content no longer changes the automatic bit rate of a long film and has all of it converted again. Their share is taken off the titles in steps of 0.5 % of the disc's capacity
- The sound of a converted video is no longer written to the cache when the timeline's audio tracks play in its place (the usual case: every new timeline has the video's sound as a track). Nothing read that file, 1.4 GB for two hours of stereo and 4 GB of 5.1. And a video with DTS sound can now be built with other sound as its track: the build stopped at the DTS that nothing played
- Discs with many moving menus, and standard-definition Blu-rays, no longer come out larger than the disc. The size of the menus (a moving menu takes about 0.8 MB a second on a DVD and 2 MB on an HD Blu-ray, so twenty of 30 seconds fill a tenth of a DVD) and of the subtitles was not counted anywhere, and the video was converted at a bit rate that fills the whole disc. On a standard-definition Blu-ray, what multiplexing adds was counted as on a DVD, and the result was 2 to 6 % larger than the estimate. Both are counted now, and shown in the usage under Disc Info (hover over it for the breakdown). The project check also says when a Blu-ray whose video goes on it as it is does not fit, as it did for a DVD
- The Build panel's **Source** has **Disc folder**, and a disc made before makes the outputs other than a disc too (Encore's Use Source with a DVD folder or a DVD volume, and the other outputs from a disc image). From a disc folder (a folder holding `VIDEO_TS` or `BDMV`, that folder itself, or a drive with a disc in it): an ISO image, a DDP image (DVD) or a disc. From a disc image: a disc folder (its files taken out) and a DDP image (DVD), besides the disc it was already written to. The project is neither built nor checked. A dual-layer DVD gets its layer break as a project build chooses it, at a cell's start on a 16-sector block (the folder's files are not changed)
- Slides with Manual advance stay on their own picture. A slide whose length is not a whole number of GOPs (2.3 seconds, say, or any length from fitting the slides to the audio) stopped on the first pictures of the next slide, and one followed by a transition stopped on the two slides half mixed. Now every slide starts exactly where its chapter does, and the transition after a slide that waits runs once the viewer goes on. Slides are also timed by the show's clock, not each rounded by itself: on an NTSC disc the fortieth 6-second slide had come a quarter of a second after its music. On an HD Blu-ray, the slide after one that waits no longer starts up to a second early, with the picture of the slide before, and a slide shorter than a second no longer plays twice
- A moving menu repeats from exactly its **Loop Point**. It went back to the nearest GOP, up to a quarter of a second away (on an HD Blu-ray with H.264, up to a second before). A loop point in the first quarter of a second stopped the building of a DVD (“chapters 1 and 2 fall in the same GOP”), and on a standard-definition Blu-ray one in the first half second sent the player to a mark that was not there
- A chapter in the empty stretch between two clips of a DVD timeline starts at its own frame. It started at the nearest group of pictures of the black there, up to a quarter of a second away
- In a timeline that mixes clips to be converted with MPEG-2 clips that go on the disc as they are, a chapter set in one of the latter now goes to the start of that clip's GOP. It used to stay where it was set, and on the disc it began at a GOP up to about a quarter of a second away; two chapters could also fall into the same GOP and stop the build. Chapters in clips to be converted stay where they are set
- While a slideshow plays from a DVD, the remote's Menu button returns to the last menu (it did nothing), and the operations turned off in the disc's **User Operations** are off in slideshows too
- Slideshows have an **Override**, a **Remote Menu** and **User Operations** of their own in Properties, as timelines have
- On a DVD, a timeline whose end action is another timeline or a slideshow stopped there in some players (seen in VLC): it jumped with an instruction the format does not allow at that place. Discs made by earlier versions are put right by building them again
- Uncompressed (LPCM) sound on a DVD is read from the right place by every player. Each packet of it says where its first sample is, and said three bytes too early: a player that goes by it, as hardware players may, would have read noise. Software players do not look, so it did not show there
- High-resolution LPCM (96 kHz, 24 bits) and MPEG audio on a DVD are sent to the player only as fast as its memory for sound takes them. About twice as much was sent ahead as the standard lets a player keep, and a player with no more memory than that would have dropped sound. DVDs with other sound stay exactly as they were
- A DVD timeline shorter than 0.4 seconds, or one with a chapter that close to its end, has a last piece of 0.4 seconds, the least DVD-Video allows: its last picture is held that long. It was as short as the pictures, down to one frame, which a player need not be ready for
- Fast forward, rewind and jumps on a DVD have the right signposts in the disc's data. The table each half second carries for them did not say where a step skips over pictures, and for subtitles it did not say how far back the one on the screen is, so a player that landed in the middle of a subtitle might show nothing until the next
- The video of a DVD title with little movement and no sound is no longer sent to the player many seconds before it is shown: the standard lets data wait in a player's memory for one second
- A DVD's playlist goes on to its next item after every item, to the end. After a slideshow it went to the slideshow's own end action; with an **Override** on the link to the playlist it ended after its first item (the override now applies after the last one); and after a menu called with the remote's Menu button, **Resume** went back to the title but the rest of the playlist did not play
- On a DVD, a link to a menu's button shows the menu with that button selected from First Play, the **Title Button**, **Remote Menu** and a playlist's end action too. It was the menu's default button. Pressing a button without a link no longer moves the selection to the default button either
- DVDs with more than 127 menus, 126 playlists or 125 targets of overrides keep to the 128 commands that DVD-Video allows in one program chain. The tables with which such a disc finds the last menu, the playlist that plays and the override had a command for each of them and went past it, so a player was free to ignore the rest. They go on in a second table now and lead to the same places
- A playlist whose end action is a chapter playlist no longer stops a DVD build with "unsupported navigation"
- Menus whose buttons play chapters of the same video are made 5 to 12 times faster. All the buttons shared one decoder, which had to jump from chapter to chapter for every frame: three seconds of a menu with four such buttons took 77 seconds, and now take 6.5
- The command line has `disccraft-cli build-from` too: without a project, it makes an image or a DDP image from a disc folder, and a disc folder or a DDP image from an image. A DVD or a Blu-ray, as the source is (the Build panel too takes a source of the other kind of disc than the project's)
- Writing to a BD-RE is checked on a real disc: a blank one and one with data on it were written, read back and found the same as the image ([#60](https://github.com/mOqOm/DiscCraft/issues/60), [#63](https://github.com/mOqOm/DiscCraft/issues/63)). A 25 GB BD-RE holds only 24.22 GB as Windows formats it, with spare areas, and a larger image stopped with "does not fit". Now DiscCraft formats the disc with a smaller spare area or none (up to 25.03 GB) when the image needs it and the drive can, and writes it itself
- An image too large for a rewritable disc is refused before the disc is touched. Before, the disc was erased first and then found too small, so what was on it was lost for nothing
- A drive in a USB case that does not tell Windows its maker and model is listed by name (`D: PIONEER BD-RW BDR-212M`) instead of its letter alone. `disccraft-cli disc-info` lists the sizes a rewritable disc can be formatted to, and the commands about recorders and discs no longer crash when the program that reads their output stops early (`disccraft-cli recorders | head -1`)
- Folders without files in the DVD-ROM / BD-ROM content are on the disc too. They were left out without a word, from a disc folder as well as from an image, and so were the empty folders of an image made into a disc folder
- Project Check says beforehand what stops the build, and the build stops at its start, with the name and the time in the message. Some of it used to come up only after all conversions had run, and Project Check had said nothing: a file that is empty or cut short, a chapter past the end of the video, two chapters in one GOP of MPEG-2 video that goes on the disc as it is, a clip of such video trimmed inside a GOP, DTS that is not at 48 kHz, ROM content in the disc's own folders, a ninth audio track on a Blu-ray, titles too long for an HD disc. A menu without buttons, a slideshow without slides and an offline file were only warnings there
- A DVD whose MPEG-2 video goes on as it is, at a rate too high for the sound beside it (9 Mbps with a DTS track, for example), no longer fails at the very end with "mux rate exceeded". Project Check says it as an error, and the build at its start: give the video a transcode preset, or use fewer or smaller audio tracks. What still fits stays a warning. PCM sound counts for the room it really takes on the disc, which is more than its bit rate (a twentieth for most, a quarter for five channels, three fifths for eight), and so do other sound formats and the subtitles. Sound that leaves converted video next to nothing, such as PCM of seven or eight channels, is a warning too. A video with a cut every few pictures is no longer refused where it fits. The video that plays instead of a chapter for a parental level counts when the bit rate is chosen, too
- Dolby Digital and DTS sound that is shorter or longer than the video no longer spoils the DVD or Blu-ray. Its bit rate was taken as the file's size over the length of the video. Beside a sound that ends early, the video was converted at a rate the disc cannot carry with it, and the build failed at the very end with "mux rate exceeded". A sound much longer than the video (a ten-minute song on a short clip) made the picture worse, or stopped the build with "too many audio tracks"
- A DVD timeline of several clips cut from busy footage and converted at a high bit rate no longer fails at the very end with "mux rate exceeded" now and then. When the pictures around a cut are too large for the disc to carry beside the sound, only those are converted once more, a little smaller: a second or so around the cut. The rest of the clips stays as it is. The same goes for a converted clip next to video that goes on the disc as it is
- A busy video converted for a DVD beside PCM sound that takes much of the disc (5.1, 96 kHz 24 bits, two stereo tracks) keeps as much of its bit rate as the sound leaves. When it could not be read in time at the usual rate, it was converted again at 85 % of that: 5.4 Mbps beside two stereo tracks, and 6.6 now. Project Check and **Disc Info** count the size of PCM as it comes out, too: five channels were a fifth too small, eight a third. A long DVD with PCM at the automatic bit rate no longer comes out up to 2 % larger than the disc (from 65 minutes with 5.1 on a single-layer disc, or two hours and a half with stereo)
- The build no longer hangs when it converts one MPEG-2 (`.m2v`) or FFV1 file twice at the same time, such as a file imported twice for two bit rates, or one that also plays instead of a chapter. It stood still for good, without an error
- A DVD image made from a `VIDEO_TS` folder of another tool starts (Source in the Build panel, `build-from` on the command line). A player finds the files at the places written in the IFOs, and the image had laid them out with the gaps DiscCraft uses, whatever the IFOs said. A folder with a VOB or a title set missing, or a VOB cut short, is refused with what is missing. It used to make a disc that stops on the way. The disc check no longer reports false errors for such discs either
- The files of the DVD-ROM / BD-ROM content keep their dates on the disc. They all had the time of the build, so photos could not be sorted by date. A disc folder made from an image keeps the dates of its files, too
- A disc folder made from an image has the files with long Japanese names, too. A name of more than 85 characters stopped the whole job. When an image has two files whose names differ only in capital letters, it now says that a Windows folder cannot hold both, and names them. One used to be written over the other without a word
- An image of a Blu-ray folder that is incomplete is no longer made without a word, to stop in the player. A file that is missing or damaged in only one of `BDMV` and `BDMV/BACKUP` is replaced by the other one. When a video file the disc plays is missing or cut short, Build names it and stops
- The project still knows the layer break of the dual-layer DVD image it built after you undo a step. Undo used to forget it
- A disc is written while DiscCraft is minimized, too. When the build of a disc ended with the window minimized, the writing did not begin until somebody brought the window back, and the progress on the taskbar button stood still
- When the build for a disc fails, the dialog of any failed build says why (only the status bar did). Closing DiscCraft at the question for the next copy's disc also deletes the image it made, which can be as large as the disc, and an update that is ready waits until every copy is written
- Discs are written faster: a dual-layer DVD image was written twice when its layer break had to be moved, and every image, VOB file and Blu-ray clip was written in pieces of 8 or 64 KB. An image of a full DVD-9 with video that goes on as it is takes about half the processor time, and a third less is written to the drive. The discs are the same
- A disc image needs room for the disc once on the drive, not twice. The whole disc folder was written first and then copied into the image. The large clips of a Blu-ray (64 MB and more) are now written straight into the image, and each other file of the folder goes as soon as it is in the image. For a 4.3 GB Blu-ray 4.3 GB are written instead of 8.5. A DVD image is still made from the folder, but needs only one VOB file (1 GB) more than the disc. A build that is stopped between the two no longer leaves the folder behind. A build into a folder is as before, and so are the images
- Video that goes on the disc as it is, and sound, are taken out of MPEG files (.mpg, .vob) about thirty times faster. A megabyte of the file was read for every picture and every sound frame. With faster writing, a standard-definition Blu-ray and a DVD-9 image of such files take about a quarter of the processor time they did
- The computer does not go to sleep while DiscCraft builds, transcodes, renders or writes a disc, with the window minimized too, nor while `disccraft-cli` works; while a film plays, the display stays on. Windows puts a computer to sleep after some time without a key, however busy it is, so a build left for the night stood still (Windows; a closed lid or **Sleep** chosen by hand still does it)
- On Linux and macOS, too, the computer does not go to sleep while DiscCraft builds, transcodes, renders or plays a film, nor while `disccraft-cli` works. Linux: where systemd (or elogind) runs, and for someone at the computer itself, not over SSH; in the Flatpak, where the desktop can be asked for it
- While a film plays, a Linux desktop is asked to keep the display on, as Windows and macOS are
- The computer does not go to sleep, either, while an AI agent has DiscCraft build, through `disccraft-cli mcp` or in the window. Such a build, left alone, stood still once the computer slept
- A build that needs more room than the drive has free asks first, with both sizes and the folder. It stopped when the drive was full, after hours for a Blu-ray. What the transcodes take is counted too, and what an earlier disc folder in the same place gives back (an earlier image stays until the new one is whole)
- `disccraft-cli build` says so too, in a warning before it starts, and goes on: the need is an estimate
- A disc image whose build is stopped, or fails, while the disc folder it is made from is being written no longer leaves that folder in `<name>.files` beside the image: it could be as large as the disc. What was converted stays, and the next build uses it
- A project in a folder that can only be read (a disc, a write-protected stick, someone else's shared folder) can be built to another place. The converted video is kept beside the project, so the build stopped there, whatever **Location** was

### Blu-ray

- A standalone FLAC soundtrack used whole on a Blu-ray now goes on the disc as LPCM, with its sample rate, bit depth and speakers as they are, instead of being converted to Dolby Digital: at 48, 96 or 192 kHz, 16 or 24 bits, in a speaker layout Blu-ray LPCM has (mono, stereo, 5.1, 7.1 and others) and within its bit-rate limit. Other FLAC (inside a video, edited, at 44.1 kHz) and DVDs convert as before (pull request #120 on GitHub, by Balrog57)
- The **Disc** panel of a Blu-ray has **Require LPCM for FLAC** (off at first, for SD and HD): the build stops, and Project Check says why, when a FLAC file on a timeline's audio track would be converted to Dolby Digital: one at 44.1 kHz, one cut, moved or joined to another clip, or one that turns out to be damaged (pull request #138 on GitHub, by Balrog57)
- The last sample of 24-bit sound is no longer lost on a Blu-ray when their number is odd. DiscCraft took 24-bit samples two at a time, and the one left over was dropped; it now goes on the disc with silence after it (pull request #138 on GitHub, by Balrog57)
- With **Keep source video** on, a source larger than HD (a 4K clip) is refused at the start of the build, saying it cannot go on an HD Blu-ray as it is and that a transcode preset converts it. A 2160p clip with TrueHD failed in the audio decoder instead, without saying why. A clip with its own transcode preset is not refused (pull request #122 on GitHub, by Balrog57)
- A Blu-ray folder build stopped or failed while its clips were being transcoded (a source that could not be read, a clip **Keep source video** refused) took the disc folder (BDMV) an earlier build had made with it. As with a DVD, the earlier folder now goes only once every clip is transcoded
- Blu-ray images (an ISO, and the image a disc is written from) left out `CERTIFICATE/id.bdmv` and its copy in `BACKUP`, which the disc folder had: they are in the image now (Encore's discs have them, and players look for them)
- The clips of a timeline stay with their sound on an HD Blu-ray whose frame rate is not the timeline's (1080p and 720p at 23.976 or 24, and 720p at 59.94 or 50). Every clip was made as many pictures as came nearest to its own length, so the clips after it started up to half a picture early or late, and this added up from clip to clip: after a dozen clips of 1.6 seconds the picture was 0.26 seconds behind its sound, and behind the chapters and subtitles. Now every clip ends at the picture nearest its end on the timeline. Only the clips whose length was wrong are converted again. A clip of H.264 that goes onto the disc as it is and lacks a picture here and there no longer overlaps the clip after it, either
- In an HD Blu-ray timeline of many clips that go onto the disc as they are, the sound, the chapters and the subtitles stay with their pictures. The timeline counts 29.97 frames a second, but such clips have 23.976 pictures a second and cannot be made longer or shorter without converting them, so each one put the clips behind it up to 17 ms away from their sound, and this added up from clip to clip: 0.2 seconds after 24 clips of 1.8 seconds. Each sound now starts at the frame nearest its picture, and chapters and subtitles exactly at theirs
- Clips of Dolby Digital files (`.ac3`) one after another on an audio track no longer get later and later. They are joined without decoding them, in frames of 32 ms, and the last frame of each clip sounds on past its end; the next clip started only behind it, 16 ms late on average, and this added up: after 24 clips of 3.4 seconds the sound was half a second behind its picture. Each clip now ends at the frame nearest to where the next one starts, so every clip is within 16 ms of its place
- A menu button linked to **Stop** stops a Blu-ray. Pressing it did nothing
- The **Override** of a link stays with the title it starts on a Blu-ray. When the viewer left that title with the remote's Top Menu button and came back with **Resume**, it was forgotten; and when a pop-up menu over it led to another title, that one took it over
- A Blu-ray menu shown for a set time whose end action is **Resume** comes up again when there is no title to go back to, as on a DVD. Playback stopped
- A Blu-ray build no longer stops with an error such as "mux: 55 late packets". This happened with video that has pictures of more than 1 MB each, such as a slideshow of detailed photographs: no sound was sent until the whole picture had been, so the sound would not have arrived in time to be played. Sound and subtitles now go between the parts of a picture
- The next-chapter button, a button that goes to a chapter, and a chapter playlist start an HD Blu-ray exactly on the chapter's first picture, when the video was converted. Until now they started up to a second before it, with the end of the scene before, because a player can only start at an I picture and the converter placed one every second, wherever that was. Every chapter now has an I picture of its own. Only the second or so around a chapter is converted for that, in the same quality, so moving a chapter does not convert the whole video again
- A chapter in MPEG-2 that goes onto a Blu-ray as it is starts at its own GOP. It started at the GOP before, half a second early or more, when the GOP is an open one (most are): a chapter goes to the first picture such a GOP shows, and a player can only start at its I picture, two pictures later. Now the disc's mark is on that one. Chapters in HD MPEG-2 in a transport stream (`.m2ts` and the like) go to its GOPs too, as those in `.m2v` and `.mpg` files do. In H.264 that goes onto the disc as it is, a chapter stays where you put it, and the status bar says now at which time a player starts it: the last I-picture before it. Trimming a long HD MPEG-2 recording no longer takes seconds
- The pop-up menu of a timeline comes up on a Blu-ray while one of its chapter playlists plays, too, and in the version of the timeline that a player set to a lower parental level plays. The remote's Pop-up Menu button did nothing there. The Project Preview shows it as well
- An audio track imported from a Blu-ray no longer has the sound of another language. It happened with discs that list their audio in another order than the file has it, or use only part of it. And a playlist with a short logo or a warning in front of the film brings in all the audio and subtitles of the film. It could end up with only the one sound the logo has
- Importing a Blu-ray reads a damaged playlist from its copy on the disc. It used to import another, shorter playlist without a word. A video file that is cut short is named and refused
- The audio tracks imported from a Blu-ray are in the disc's order. DTS, and the Dolby Digital taken out of Dolby TrueHD, came after all the others, so a film whose main sound is DTS could play its commentary first on the new disc
- Two Blu-rays imported one right after the other no longer get each other's subtitles and sound. While the first one's were still being taken out, those of a second disc with the same title, or with none, went into the same files, and both timelines had those of one disc. It could happen to the titles of one disc, too, when its name is longer than 42 letters
- On a Blu-ray, a button that chooses only an audio track leaves the subtitles as they are, in a pop-up menu too. In VLC and other players built on libbluray, the subtitles went off. The same goes for the disc's own **Set Audio**
- The buttons of a menu made from a Blu-ray's menu lead where the disc's buttons lead. One that opens another menu of the disc is left out; it played that menu's background as if it were a film. What the disc plays in a row (the film after a button's transition, one episode after another) plays in a row on the new disc, too. The menu came back after the first part
- A menu made from a Blu-ray's menu looks as it does there. A still menu comes in as a still picture with its duration and end action, not as one second of video played again and again; a moving one keeps its number of loops and its loop point. Lettering the disc draws with the buttons comes in as a picture over the background (it was missing), and the menu of a 16:9 disc in standard definition is 16:9 (it was 4:3)
- The buttons of a menu made from a Blu-ray's menu choose the audio and the subtitles they choose on the disc, and those that start as soon as they are selected do so. Every one of them played the first audio track, and waited for Enter
- Fixed the clips of titles with video at a high bit rate (above about 35 Mbps), which sent their data tens of seconds before it is played; with long titles the build stopped with "late packets".
- The Project Check now warns when the bit rate chosen for a clip in **Transcode Settings** does not fit on a Blu-ray beside the sound (5.1 LPCM at 96 kHz, for example), and says the highest one that does. With long titles the build stopped after all the conversions.
- **A Blu-ray build that used to finish may now stop.** When a clip that goes on the disc as it is (MPEG-2 of 35 Mbps beside 5.1 LPCM at 96 kHz, for example) is so fast that a player cannot have its video in time beside the sound, the build stops at its start, as Encore's does, and the Project Check shows an error. The message names the timeline, the clip and the time, and says how much the clip takes and how much there is room for. What helps: a lower bit rate or a transcode preset for the clip, Dolby Digital in place of LPCM, or fewer audio tracks. Until now such a disc was made without a word, and gave the player's memory more than it holds. The pictures in the file are counted, not the highest rate the file says it may have, so short peaks that a player makes up for stop nothing. A clip converted at a bit rate you chose stops the build in the same way, once it is converted, and only if its video really takes that much. Video that DiscCraft converts at its own rates is not affected
- Blu-ray clips carry the clock a player sets itself by without a gap. At the start of nearly every clip with sound it was missing for about a quarter of a second, and the standard allows a tenth; software players do not mind
- A Blu-ray's video is sent to the player only as fast as the player's memory takes it. Where the picture had been calm, up to five times as much was sent ahead as the standard lets a player keep (1080i; twice as much in SD), and a player with no more memory than that would have lost some of it and shown broken pictures. Software players keep as much as they get
- The packets of SD video and of Dolby Digital (AC-3) sound on a Blu-ray come at the pace a player takes them in, as on Encore's discs. They came in bursts, up to 300 times what the first buffer of a player that goes by the standard holds
- Fast forward, rewind and skipping on a Blu-ray can show whole pictures on every player. For each picture that playback can start at, the disc says how much a player has to read to have all of it, and DiscCraft always wrote the smallest size (under 128 KB), though such pictures are often 100 to 700 KB and can reach 3 MB. A player that reads only that much would show a broken picture. The sizes are now the real ones, as on Encore's discs
- The H.264 video DiscCraft makes for a Blu-ray (titles, slideshows and HD menus) says how large a buffer a player needs for it, and when each picture is to be decoded and shown, as Encore's discs do. It said nothing of it; software players do not mind, but a player that goes by the standard works with these numbers. Videos converted before are not converted again, and H.264 that goes onto the disc as it is stays as it is
- The H.264 video an NVIDIA graphics card converts for a Blu-ray (with the hardware encoder turned on in Preferences) says the right size of the buffer and the right times too. The card wrote its own, which were wrong: a buffer of up to 40 Mbit, where a Blu-ray player has 30, and pictures shown up to a frame and a half away from their times. Videos converted by earlier versions are put right when the disc is built, without being converted again. Only a video that needs more than the 30 Mbit is converted again: that could happen with a maximum bitrate above 30 Mbps. With a constant bitrate, the card no longer fills quiet scenes up with padding, as the processor never did: 10 seconds of 1080i at 40 Mbps went from 49.6 to 22.2 MB
- On a 1080i Blu-ray whose H.264 an NVIDIA graphics card converted, the picture no longer stops for up to a second at the first chapter (or the first gap between clips) in players built on ffmpeg. The short stretch around a chapter is converted on the processor, and these players left out its first 15 to 26 pictures. Titles with parts from the card and parts from the processor also say how large a buffer they need now, which was left out of them. The discs have to be built again for it; the videos are not converted again
- Building a standard-definition Blu-ray no longer keeps the video of the whole disc in memory: 2.4 GB of titles took 3 GB of memory, now 0.4 GB
- Building a Blu-ray no longer keeps the sound of the whole disc in memory, either. All of it was read before the first title was written: 0.7 GB for an hour of stereo PCM, 6.2 GB for an hour of 5.1 at 96 kHz and 24 bits, also where it goes on after the end of its video. Now it is read as each title is written. A 4.3 GB disc of five titles of ten minutes took 3.5 GB of memory, now 0.27 GB. The disc is the same, byte for byte
- The H.264 video the processor converts for a Blu-ray keeps to what a player's buffer holds where a picture comes out of black, or of a still picture, without a cut: a film that fades in, or a white title on black that dissolves into a photo. The first second of such a picture took up to two and a half times the maximum bitrate. With a high bitrate it needed up to 69 Mbit of a buffer of 30, so on a player that goes by the standard the pictures came late and stood still for a moment. DiscCraft now looks over what it converted, and converts only such a stretch again, at the finest quality that fits. Everything else stays bit for bit as it was. Videos converted by earlier versions are put right when the disc is built: only such stretches of them are converted again. The same goes for the moving menus and the slideshows of an HD Blu-ray (a title slide on black that dissolves into a photo needed 58 Mbit, a menu's video that fades in from black up to 82); the ones that came out wrong are made again
- An HD Blu-ray title of several clips is in the player's buffer in time where one clip is joined to the next. Each clip was converted as if the buffer were full at its start, but a clip that ends on a busy picture leaves it empty. On 1080i discs (MPEG-2) with a high bitrate about every fifth join needed more than a player has, up to 17 Mbit of 9.8, and a player with no more than that could have shown broken pictures there. Now only the second or so around such a join is converted again, a little smaller. Your clips' conversions are kept, and all other joins stay as they were

### Conversion

- A long clip becomes H.264 for a Blu-ray in about half the time when the processor makes it. The encoder keeps four or five threads busy, however many the processor has. A clip is now converted in stretches, several at the same time, and they are joined at pictures where playback can start: 3 minutes 25 seconds of 1080p film took 277 seconds instead of 505 on a 24-core processor that other programs kept busy as well. This goes for conversions in one pass of clips of 20 seconds or more. Two passes are made as before, as they looked worse in stretches. At the same size the picture quality is the same (VMAF within 0.07), and the maximum bitrate and a player's buffer hold where two stretches meet, too. Up to eight stretches are converted at a time, but no more than **Transcodes at a time** in Preferences ▸ Memory says. Each takes about 0.7 GB of memory for 1080p, and all of them no more than half of the installed memory. Videos already converted are not converted again
- A disc with more than a handful of H.264 or HEVC titles, or with a timeline of many such clips, is converted several times faster. DiscCraft converts as many at a time as the processor has cores, and from about six on they took the decoded pictures away from each other and decoded the same ones again and again, the more the longer the videos were. Now they have more memory for the pictures (up to 4 GB for all together, and no more than an eighth of the installed memory above the 1 GB they had), and no more than eight such videos are converted at a time. On a 24-core processor that other programs kept busy as well, a DVD of twelve 1080p clips of 12 seconds took 50 seconds instead of 152. One of twelve clips of 68 seconds took 4 minutes 23 seconds; before, it was not a quarter done after 17 minutes. The disc is the same, byte for byte
- Conversion inside an NVIDIA graphics card (when the hardware encoder is turned on in Preferences) now takes every interlaced H.264 source that is upright and in BT.709 too (in an MP4 / MOV / MKV file or a transport stream): 1080i to 720p or 1080p, at another frame rate, and to an SD Blu-ray's 480i or 576i. Until now these were decoded, deinterlaced and scaled on the processor and only encoded on the card; the card was used throughout only for 1080i of the same height and rate. DiscCraft's own deinterlacer and scaler now run on the card and make the same pictures as on the processor, to the bit, so the picture quality is that of the hardware encoder as before. 1080i (H.264 at 24 Mbps) to 720p59.94 went from 101 to about 600 frames a second, to 1080p23.976 from 81 to 280, to 480i from 96 to 560 ([#87](https://github.com/mOqOm/DiscCraft/issues/87))
- Conversion inside an NVIDIA graphics card scales the picture with the same filter as the processor now (the one of Use Maximum Render Quality). Until now the card's own scaler did it, and made a worse picture than the processor where the source and the disc differ in size. The pictures the encoder gets are the processor's to the bit for 8-bit BT.709 video, and very close for 10-bit and HDR video. The drop from the source (100 − VMAF, natural clips at 15 Mbps) went from −14.1 % to −10.9 % for 1080p50 to 720p50, from −21.6 % to −19.9 % for 4K to 1080p25, from −22.5 % to −15.0 % for 4K to 720p50 and from −18.3 % to −9.1 % for 720p enlarged to 1080p25. It is 1 to 9 % slower (4K 10-bit HEVC to 1080p: 298 to 285 frames a second). A video of the disc's own size is not scaled, as before ([#87](https://github.com/mOqOm/DiscCraft/issues/87))
- HDR (HLG and PQ) and BT.2020 video is converted faster where it does not go through an NVIDIA graphics card: its pictures are no longer turned into RGB and back. Moving the colors of a 4K picture and scaling it takes 5 to 9 ms instead of about 26. A 4-second 4K HLG clip became MPEG-2 for a Blu-ray in 7.4 seconds instead of 11.6, and a DVD in 17.5 instead of 22.6 (most of the rest is decoding it). H.264 on the processor gains little from this, as its encoder is the slowest part. The colors are the same ([#87](https://github.com/mOqOm/DiscCraft/issues/87))
- DVDs and MPEG-2 Blu-rays are converted faster. The MPEG-2 encoder codes 2.5 to 3.7 times as many pictures a second, pictures are scaled in less time, the lines interlaced video lacks at each moment are made some 40 times as fast, and the first look over a title makes only what it looks at. On a 24-core processor, an 83-second 720p clip became a DVD in 8 seconds instead of 21, and 20 seconds of 1080i AVCHD in 8 instead of 21, from a third to a half less work in all. The output is the same, byte for byte, so videos already converted are not converted again
- Slideshows are made faster. The photos are opened ahead while the one before is coded, and the pictures of slides that pan, zoom or dissolve are made with the same quick sums as video: 30 photos of 12 megapixels with random pan and zoom and dissolves became a DVD in 25 seconds instead of 43, without them in 12 instead of 17, and an MPEG-2 Blu-ray of five photos takes a third of the time. The output is the same, byte for byte
- Scaling pictures on the processor takes about a third less time: 7.7 ms instead of 11.1 for a 4K picture made 1080p, and 2.5 ms instead of 3.8 for a 1080p picture made the size of a DVD's. A DVD made from 1080p50 video at the highest quality is done about 7 % sooner (most of the rest is decoding and encoding). The pictures are the same, byte for byte
- 4:4:4 video (ProRes 4444, H.264 High 4:4:4, FFV1) and video with transparency is converted faster, as its pictures are no longer turned into RGB and back: 3 seconds of 1080p ProRes 4444 become a DVD in 1.9 seconds instead of 3.1. The colors are a little closer to the source too (PSNR up by 0.07 to 0.28 dB on three natural clips) ([#87](https://github.com/mOqOm/DiscCraft/issues/87))
- FFV1 files are read faster, as the slices of a picture are decoded side by side: a 1080p picture of 10-bit RGB in 24 slices takes 25 ms instead of 221, one of 4:2:0 in 4 slices 17 instead of 72. 3 seconds of 1080p FFV1 become a DVD in 5.8 seconds instead of 24.9
- The clips of a DVD timeline converted with a 23.976 preset stay with their sound. Each clip was cut out of its conversion with the 3:2 pull-down it had there, up to a frame shorter or longer than on the timeline, and this added up from clip to clip: after 14 clips of 1.3 seconds the picture was 0.28 seconds ahead of its sound. A clip could also start on the second field of a frame, and a clip of a single frame stopped the build. Now the pictures of each clip share its length on the timeline evenly, starting on a whole frame. Only timelines of several such clips are joined again; nothing is converted anew
- MKV and WebM files of 24, 30 or 60 frames a second, and MP4 files that count time in milliseconds, no longer stutter at regular intervals on a DVD or a Blu-ray. Their times are rounded to milliseconds, and every 17 to 42 seconds, where one picture has to be left out to keep to the disc's 23.976, 29.97 or 59.94, pictures were left out and shown twice in turn for about half a second. A file at the disc's own rate whose pictures start just over a frame after its sound did so all the way through. Only the conversions of such files are made again
- Film with 3:2 pull-down (the `.vob` files of a film DVD, and MKV files copied from one) is converted with each picture at its own time. Some say the time of one picture in twelve only, and the others were counted as video: the picture ran up to a tenth of a second ahead of its sound and stood still for a moment every half second. On a 23.976p Blu-ray and with a 23.976 DVD preset up to every second picture was also left out and the one before it shown twice; now each is there once
- An MP4 or MOV that was cut without converting it (with a phone's trim, LosslessCut or ffmpeg's `-c copy`) starts with the picture it was cut at. Such files hide what comes before the cut, often only to the nearest millisecond, and the disc could show the last picture of the part that was cut off for one frame. Only the conversions of the files that did so are made again
- MPEG-2 that goes onto a DVD or a standard-definition Blu-ray as it is keeps its shape on a timeline of the other one: a 4:3 video on a 16:9 timeline, or a 16:9 one on a 4:3 timeline, was stretched to fill it. Such a video is now converted with black bars, as any other is, and the Project panel says so. If the file merely says the wrong shape, set the right one with **Interpret Footage…** and it goes on unconverted as before
- Video that is mostly noise (an untuned channel, very strong film grain) no longer stops the build with "VBV underflow" when the bit rate is low (a disc with much sound, a low preset). Even the coarsest quantizer of MPEG-2 could not make such pictures small enough; now the finest detail is left out until they fit. Such video also keeps to the bit rate that was set: strong grain at 1 Mbps had ended 16 % over it. Other video comes out the same, byte for byte
- Interlaced video that moves up or down fast (DVDs and MPEG-2 Blu-rays converted from it) no longer shows blocks out of place in some players. Where a block's two fields had moved very far, the movement was written with a number larger than the format allows there; players built on ffmpeg could then take the next blocks from the wrong place, and they stayed wrong until the next I picture, up to half a second later. Film on an NTSC DVD also keeps to the player's buffer as a strict player counts it: near the maximum bit rate, a picture could come up to a field late

### Menus

- A menu with more than 16 PSDs or PhotoCraft pictures on it could stay undrawn in the Menu Viewer. Only 16 of the pictures read were kept, so the first ones made way for the later ones and were read again in the background without end. Up to 256 small pictures are kept now, and a menu whose pictures are larger than 512 MB together is drawn too. A Library layer set or an imported file was sometimes not placed while many other pictures were being read, with a “still being read” error; that is fixed as well
- **Edit Menu in PhotoCraft**, **Save Menu as File…** and **Create EffectCraft Composition…** held the window still while the menu was written as a PSD. That is usually a moment, but it took seconds while every processor was busy, during a build for one (PhotoCraft's PSD writer slows down badly under load). The PSD is now written in the background and opened once it is written (pressing again meanwhile does not write a second one)
- The lines a paragraph text's box leaves out can go on in another frame (beyond Encore, which only marks them): **Object ▸ Thread Text into New Frame** adds an empty frame of the same size beside the box and the lines flow into it. The frames are one text, edited and formatted from any of them, and flow again after every change; **Object ▸ Remove Text Threading** makes each frame a text of its own again ([#97](https://github.com/mOqOm/DiscCraft/issues/97))
- Arrows drawn by hand between buttons (with **Automatically Route Buttons** off) stay with their buttons when a button is deleted or the buttons are renumbered. They kept the old numbers, so they led to other buttons on the disc. An arrow to a deleted button now leads where that button's own arrow did. **Convert to Object** also no longer leaves links, overrides and end actions that choose a button of the menu pointing at the button next to theirs
- A button with a video thumbnail shows its chapter's own picture on timelines of several clips and of trimmed clips. It took the picture from the timeline's first video at the timeline's time, so a chapter in a later clip, or behind a trimmed start, showed another scene or nothing. Moving thumbnails follow too, and stop at the end of a trimmed clip
- **Create Multi-Page Chapter Index** on a menu that has pages already (used a second time, for example) adds only the pages it needs. Each new page brought copies of all the others, which no list showed and which went on the disc; started on a later page, it put the chapters on copies of the first one
- A PSD imported as an asset and used as a menu's background stays in the Project panel when the project is opened again. It was taken for the menu's own file, and left the project altogether when the menu got another background
- The selected button stays highlighted while a moving DVD menu with a **Loop Point** repeats. Some players (VLC, for one) lost the highlight when the menu reached its loop point, and the viewer could no longer see which button was selected
- **Create Multi-Page Chapter Index** used again on an index it made brings the index up to date with the timeline's chapters. It added a second set of pages and left the first one on the disc, where nothing led to it. Now the pages are used again and keep what was changed on them, the last page gets its missing buttons back when there are more chapters, and pages without a chapter are removed. This also works for an index made without a template, whose pages are menus of their own
- Project Check warns when First Play, the **Title Button**, an end action, a remote's menu or an override chooses a button its menu does not have. The menu then opens on its default button, and nothing said so
- The picture behind a pop-up menu in the Menu Viewer (**Background Timeline** and **Background Frame**) is the one that plays at that frame on timelines of several clips and of trimmed clips too, and stays the same picture when clips are moved or trimmed. It was always taken from the timeline's first video
- Colors 2 and 3 of button highlights on a DVD are the ones chosen when the buttons use several highlight groups. The disc holds 16 colors for a menu, and some of them were kept for colors that never show, so later ones were replaced by the nearest color there was, sometimes a very different one. Of 300 random menus 76 had a wrong color; now 2 do (they show more than 16 colors, and the most similar ones share one)
- With **Automatically Route Buttons** on, the arrow keys lead from every button of a menu to every other one. Where the buttons of a row line up with none above or below them (or those of a column with none beside them), the arrow keys went round in that row and never left it, and Project Check warned of the buttons outside it: on about one of a hundred menus with scattered buttons. Such a menu gets one more route, between the nearest buttons; the routes of all others stay as they were, and as Encore's
- On a Blu-ray menu with pages and on a pop-up menu, a highlight that is not fully opaque lies on the menu's picture, as in the menu viewer. It took the picture's place, so the video showed through the panel of a pop-up under the selected button, and a highlight with an opacity of 0 % cut a hole in it
- On a Blu-ray menu with pages and on a pop-up menu, the menu's picture is whole between buttons that are close together or a few pixels out of line. Where less than 8 pixels were between two buttons' edges the picture was left out, and the video showed as a thin line, sometimes across the whole panel
- The sound, duration, loops, loop point, motion buttons, aspect ratio, rich color highlights and user operations of a menu with pages go to all its pages, as in Encore. They went only to the page they were set on: with a sound added after the page, the second page was silent, and on a Blu-ray the background video started over at every page turn. The End Action stays a setting of each page, and on a Blu-ray a page with an End Action of its own keeps it (the first page's was used)
- A still menu with sound is as long as its Duration. With both set, the Duration was left out and the menu was as long as the sound: it went to its End Action when the sound was over, and a sound longer than 120 seconds was cut there whatever the Duration said. A longer sound is now cut at the Duration and silence follows a shorter one; without a Duration the menu still has the length of the sound (up to 120 seconds)
- A pop-up menu chosen as the **Remote Menu** of a slideshow pops up over the slides on a Blu-ray, as over a timeline. The remote's Pop-up Menu button did nothing there, and the project check said that no timeline opens the menu
- Menus with photos are drawn at once. The photos behind and on a menu were read from their files and made smaller again at every change, and for every frame of a moving menu: a 12-megapixel photo took a quarter of a second each time. Building a DVD of such menus with moving buttons takes about a ninth of the processor time. The pictures are the same

### Subtitles

- A player can now get a Blu-ray's subtitles ready before they are shown. The disc said that they may be read at the very moment they are shown, so a player that keeps to the times on the disc could show them up to a tenth of a second late. They are now read ahead by the time the rules for players give (some 0.07 to 0.1 seconds on 1920 x 1080). When they are shown does not change. Where two subtitles are less than that apart, the first one ends a little sooner, or stays until the second one is shown, whichever is nearer to its time (within 0.05 seconds)
- An SRT subtitle export split a subtitle whose text had an empty line in two, and DiscCraft could not import the file back (an empty line ends a subtitle in SRT, so it is no longer written, nor is a subtitle with no text). Importing a text script lost a line after a line break inside a subtitle when it started with "#", and made a subtitle of its own from one that read "number time time text"; both now stay the subtitle's text. The line numbers in image and text script errors counted CR LF line ends twice
- Double-clicking a subtitle clip in the timeline now takes the playhead to the clip's start, as in Encore, so that the Monitor shows the subtitle (it stayed where you clicked). The manual said a double click in the timeline edits the text; it is the subtitle on the Monitor that is double-clicked for that, and the manual now says so
- An SRT file with an empty line inside a subtitle, or with a block whose timing line is missing, was refused whole ("missing timing line"). As ffmpeg and VLC do, those lines are now read as the rest of the subtitle before them; a subtitle whose first line is empty takes the lines after it
- When two subtitles were on the screen at the same time (two people speaking, a sign over a line of dialogue, times that run into each other), a DVD dropped the first one as the second appeared, and a Blu-ray build stopped with "subtitles overlap". They are now shown together: the later one moves clear of the one already there and stays in its place. An overlap of less than 0.4 seconds ends the earlier subtitle where the next one starts
- Subtitles that go on past the end of the video (a subtitle file longer than the trimmed video, a credit after the end) were written on the disc with their times: a 20-second title with a subtitle at 30 seconds made a DVD player hold the last picture for ten seconds, and left ten seconds of subtitles behind the last picture of a Blu-ray clip. Subtitles now end with the video, as the sound does
- Subtitle characters that the Japanese subtitle font does not have (Korean, Arabic, Hebrew, Thai, Hindi, simplified Chinese, pictographs such as 😀) came out as boxes on the disc. They are now drawn in a font of this computer that has them
- A long subtitle line without a line break ran from edge to edge of the picture, and out of it when it was set to the left or the right. Lines are now broken at the title-safe width, which is what the project check already reckoned with
- A subtitle of nothing but invisible characters (a zero-width space, empty tags), as files from the web have, stopped the whole build with "cue is outside the frame". It is now left out
- Subtitle files in an older encoding other than Shift_JIS (Windows-1252 for French, German or Spanish, Windows-1251 for Russian, GBK, Big5, EUC-KR, EUC-JP) were read as Shift_JIS and came out garbled. The encoding is now recognized from the text
- Formatting in subtitle files was shown as text: `{\an8}` and the other ASS codes many SRT files carry, `<s>`, and in WebVTT the speaker and class tags, the times inside a line, `&amp;` and the like. `{\an8}` now puts the subtitle at the top of the picture. WebVTT subtitles taken out of a WebM video also showed the cue's name and settings (`line:0`)
- A line with a lone "<" ("I <3 you") was shown twice from its start
- Subtitles of an SRT file with no empty line between them were read as one, with the next one's number and times as its text. A time without milliseconds, with spaces inside or before 0:00, or line ends of old Macintosh files made DiscCraft refuse the whole file
- A `.sup` file whose decoding times are 0, as many tools write them, put all its subtitles at the very beginning of a Blu-ray clip, long before they are shown. Each is now next to its picture
- A `.sup` made for another frame size (a 1920 x 1080 disc's subtitles on a 720p or standard-definition Blu-ray title) kept its coordinates and lay mostly outside the picture, and a PAL VobSub on an NTSC DVD lay below it. Both are now scaled to the title's frame
- A VobSub whose `.idx` is not in time order, or whose time offset takes subtitles before the start, stopped a DVD build ("subpicture units must be sorted by pts", "negative subpicture pts"), and an `.idx` with a stream name not in UTF-8 could not be read
- Subtitles did not follow the video when the start of a clip was trimmed or a clip was ripple deleted or moved: trimming five seconds off the start moved the sound and the chapters five seconds earlier, but every subtitle, in the Monitor and on the disc, came five seconds late. Subtitle tracks now follow the edits of the video clips as linked sound does, text as well as `.sup` and VobSub pictures, and trimming back or undoing brings the subtitles back. **Subtitles in the Video** added after a trim are also in time. The subtitle files themselves are not changed, and projects saved by earlier versions open as they were
- The Monitor and the preview drew text subtitles in their own way: a long line ran out of the picture, only one of two subtitles shown together appeared, and the letters had another font, size and outline than on the disc. They now show the very picture that goes on the disc
- The outline of text subtitles no longer has gaps: where the edge of a stem covered exactly half of its pixels, as with some fonts and sizes, the outline was missing all along that side of the letter
- A DVD whose subtitle tracks have more than 16 colors together (text with two VobSub tracks of different discs, speakers in colors of their own, several Blu-ray subtitles) was refused. Colors beyond the sixteen a DVD title has now take the nearest of them, and text leaves more of the sixteen to the other tracks
- The project check now warns of subtitles with characters that no font of the computer has, which would be boxes on the disc, and names the characters
- Subtitle tracks made of a disc's own pictures (`.sup` and VobSub `.idx` + `.sub`) now show in the Monitor and the preview, with the picture the disc will have: in the DVD's four colors or the Blu-ray's own, at the disc's size and place, and moved with the clips. Until now nothing was shown and the status bar said "invalid menu"
- The outline of drawn subtitles on an HD disc (Blu-ray) is as wide beside the letters as on a DVD: it was the same few pixels on every disc, less than half as wide at 1080 lines. DVDs are unchanged
- **Timeline ▸ Import Subtitles ▸ Subtitles in the Video** now takes the subtitles inside every clip on the timeline, not only those of the first one. Subtitles of the same language and kind go on one track, each at its clip's place, and a track that was made with the timeline is extended. They follow their clips when these are trimmed, moved or taken off. Choosing it again no longer adds the same tracks a second time
- VobSub subtitles that change color inside one picture (a line or a word in another color) now have the right colors. On a DVD the changed part came out in other colors, and a Blu-ray left the whole subtitle out. A VobSub subtitle that fades out is no longer invisible on a Blu-ray
- Subtitles keep their place. Exporting to SRT writes it in front of the text (`{\an8}`: at the top), and the alignment of ASS / SSA subtitles (files and those inside an MKV) and WebVTT's `line:`, `position:` and `align:` are read as far as a DiscCraft subtitle can be placed: from the top to the bottom, and left, center or right
- A VobSub `.idx` with several languages: adding it to a timeline makes a subtitle track of every language in it, not only of the first
- Menu text and button labels: characters that the chosen font lacks (Japanese in Arial; Korean, Arabic or Thai letters and pictographs in a Japanese font) are now drawn in a font of this computer that has them, in the editor and on the disc, as in subtitles. They came out as boxes, or not, depending on what else had been drawn before, so that a disc could have boxes where the editor had letters. The Project Check names the characters that no font has
- When PGS (`.sup`) or VobSub (`.idx` and `.sub`) subtitles are cut short, or the `.sub` is missing, Project Check says so before the build. The build used to stop there once its conversions were done
- When the subtitles of several Blu-ray or MKV clips (`.sup`, PGS) are joined on one timeline, the first one of a clip can no longer be skipped by a player. Each clip's subtitles kept their own count, so the last of one clip and the first of the next could have the same number, which tells a player that nothing has changed
- VobSub subtitles that fade in and out, or whose words light up one after another, do so on a Blu-ray, too. They appeared and went away at once there, in the color and strength they have the longest
- The place of WebVTT subtitles inside an MKV (`line:`, `position:` and `align:`) is read, as that of a `.vtt` file is. They all stood at the bottom in the middle
- **Import Subtitles** offers the subtitle language of the preferences (else the disc's or the interface's) when the file's name does not tell one; it was always Japanese. Names such as `movie.pt-BR.srt` and `movie.en.forced.srt` tell their language too, also when the file is dropped on a timeline
- Two videos of the same name in different folders, such as the `title_t00.mkv` of two discs, each keep the subtitles inside them. Those of the second were written over those of the first, so both titles showed the second one's. A subtitle file that was edited in another application is not written over either when its video is imported again: the subtitles as they are in the video go into a file with a number (`title_t00-2.1.en.srt`)
- When a video is exported again with other subtitles, **Timeline ▸ Import Subtitles ▸ Subtitles in the Video** puts the new ones in the place of the old ones. They were added as a second track of the same language. Subtitles you have edited stay, and the new ones come beside them
- **Next Subtitle** on the Monitor goes on from a subtitle whose time lies between two frames, as most times in subtitle files do. It went to the same subtitle again and again

### Library and styles

- When your own library (`library.json`) or styles (`styles.json`) file could not be read (a save stopped half-way, a hand edit that broke it, an item of a kind only a newer DiscCraft knows), it was read as empty, and the next item added or deleted wrote every item away. An unreadable file is now moved to `library.unreadable.json` (or the like) and kept; items of an unknown kind are kept and written back with the rest. The files are written through a temporary file, so a stop half-way leaves the previous one
- Placing a Library layer set or replacement layer on a menu held the window still while each layer's picture was written as a PSD (seconds a layer while every processor was busy, during a build for one). The pictures are now written in the background and placed once they are written
- Choosing another, empty folder for **Library Content** in the preferences takes the files of the items and your own styles along. Items made from files could not be placed any more, and the styles were gone at the next start
- A file added to the Library under the name of one that was deleted before is previewed with its own picture, not with the deleted one's

### Interface

- **Override** can be set when the link leads to a chapter playlist too (for the first play, a timeline, a menu and a button). The field stayed unavailable, although the disc honors it
- A few English messages used British spelling (cancelled, colour); they now use American spelling, as the rest of the interface and the Crafting Apps' shared words do (import and save canceled, the image script's color mapping, the whole-text formatting tip). In Japanese the color mapping's heading reads 色 instead of カラー
- **View ▸ Zoom In / Zoom Out / Fit in Window** (+ / - / \) now zoom the Menu Viewer when it is in front (they only worked on the timeline). **View ▸ Actual Size** (Ctrl+1) is new, as in Encore
- **View ▸ Show Menu Image** (Ctrl+2) is new, as in Encore: it shows the menu without its subpicture highlights. With **Show Normal / Selected / Activated Subpicture** (Ctrl+3 / Ctrl+4 / Ctrl+5) it makes a choice of four, so choosing the highlight already shown keeps it (it used to hide it); the Menu Viewer's highlight buttons still hide theirs when pressed again
- The names of chapters that have none of their own ("Chapter 4") keep up with the chapters' numbers when one is added in between, moved or removed. Adding one in between left two chapters of the same name, also in the list of link targets and on the buttons of a chapter index
- When a video clip is moved, trimmed or deleted, the sound that follows it no longer ends up over another sound of the same audio track. On the disc the first of the two played to its end and the beginning of the other was lost. A clip now stops where its sound meets another one, a sound that runs into the next one is cut there, and a trim or deletion that would cover a sound entirely is refused and says where. A clip's sound that was trimmed shorter than its picture also stays so when any clip is edited; it went back to the picture's length
- A chapter's poster frame (its picture on menus) stays on its picture when a video clip is trimmed, moved or deleted. Unless the chapter itself moved with the clip, the poster frame kept its time and showed another picture, or none past the end. A chapter point or a poster frame can also no longer be put past the end of the timeline: dragged to the very end it goes on the last frame, and a time typed past that is refused
- Names in Korean, Chinese, Thai and other scripts (files, menus, buttons) can be read in the lists and Properties; they were boxes. The computer's own font of a script is loaded the first time a character of it appears
- A layer break set by hand stays on its picture when a video clip is trimmed, moved or deleted, as chapter points do, and goes back to automatic when its picture or its timeline is deleted. It kept its time, so the layers changed at another picture, and past the end of the timeline the build stopped. A break can no longer be set past the end
- A project moved to another folder or PC together with its files finds its **DVD-ROM content** / **BD-ROM content** folder too. It kept the old place, and the build stopped
- When files of a project were moved or their folder was renamed, showing it one of them with **Replace Asset…** finds the others that moved with it too (assets, subtitle pictures, located transcoded files, the ROM content folder, the disc label). Each had to be shown one by one. Opening a project whose files are gone now says how many are missing, and marks them **[offline]** in the Project panel: they were not marked until they were imported again, so **Locate Asset…** could not be chosen. A file that is back is no longer marked
- What DiscCraft makes for a project before it is first saved (the subtitles and DTS sound taken out of videos and discs, the pictures placed from the Library, the menus' PSD files) is kept beside the project when it is saved. The saved project kept pointing at the computer's temporary folder: the files were gone once the system emptied it, or on another PC. A project saved earlier is put right when it is saved again, if the files are still there
- The project check and the capacity keep up with the edits in a film with several subtitle tracks: two hours with four tracks took 2.7 seconds after every edit, and take 0.14. Menus and subtitles are drawn a little faster too
- Deleting an asset is refused when a chapter's parental alternative uses it, or a slideshow as its second or later sound: it was deleted and left a gap there
- Project Check no longer calls a timeline or menu orphaned when only an override (a menu's, a button's or First Play's) or a timeline's parental alternative leads to it
- Project Check no longer calls it an error when a chapter of MPEG-2 video that goes on a DVD as it is does not start at a closed GOP (DVDs have such chapters, and the build makes them), or when a Blu-ray has more than 99 titles
- MPEG-2 video with longer GOPs than DVD-Video allows (more than 18 frames in NTSC, 15 in PAL, as they are shown) is converted for a DVD, like any other video that does not fit. Such a file went on the disc as it was, which a player need not play, and one with a GOP of more than a second stopped the build at its very end. Many editing programs and converters write such files: a project with one now takes the time and the cache space of a conversion, and a little of its picture quality (0.8 to 2.2 points of VMAF from files of 4 to 8 Mbps, on one natural clip). Only the part that plays counts, and files within the limits still go on the disc unchanged. Project Check says that the file is converted, and the asset's **DVD Transcode Status** why, with the length and place of the longest GOP. To have such a video on the disc as it is, make it with GOPs of 15 frames or fewer, or trim the long ones off
- Project Check tells of H.264 and MPEG-2 video that goes on a Blu-ray as it is with longer GOPs than a Blu-ray's (a second, or two in video that is never faster than 15 Mbps), with the length and place of the longest one that plays. x264, and the many programs that use it, write GOPs of up to 250 frames unless they are told otherwise. A film made so at 23.976 frames a second went on the disc without a word, and a player can start or jump only every ten seconds in it, and need not play it at all. It still goes on the disc unchanged; a quality preset converts it
- A Dolby Digital file (`.ac3`) at 44.1 or 32 kHz is converted to 48 kHz like other sound. The build stopped at it
- Project Check says when **Keep source video** is on and a video is larger than an HD Blu-ray's 1920x1080. Only the build said so, and only that: when the video's sound cannot go on the disc either, both are said at once now
- Sound DiscCraft cannot decode (DTS, Dolby TrueHD, MLP) is refused with its name where it is chosen: for a menu or a slideshow, as a part of an audio track, or when a `.thd` or `.mlp` file is dropped on the window. Before, the build stopped at it at the end. DTS still goes on the disc as it is, as an audio track. A timeline made from a video gets the sound tracks that a disc can have, and the status bar names the others. Project Check says when a title's sound is such sound; a disc made from a transport stream with DTS was silent without a word
- A Dolby Digital file (`.ac3`) of more than 448 kbps is converted for a DVD, which allows no more; 5.1 stays 5.1. It went on the disc as it is, up to 640 kbps, and a DVD player need not play that. On a Blu-ray it still goes on as it is
- A chapter placed in the empty stretch in front of a video clip stays where it is put (beside MPEG-2 that goes on the disc as it is, it went into a clip far away). When the clip is moved up and the stretch gets shorter, the chapters that were in it go with it; they stayed behind the end of the video and stopped the build
- Changing the TV standard in the disc's properties keeps the cuts of the clips, the places of the sounds and the chapters at the same times. From NTSC to PAL, a clip cut to 5 to 15 seconds became 6 to 18 seconds, and the sounds and chapters were off, too
- The control channel (`--control`, also used by `disccraft-cli mcp --bridge`) no longer replaces a project with unsaved changes without a word, and no longer changes the project while a build runs or a disc is written. Such a command is refused and the error says why, as the window's own menus do; `"discardChanges": true` opens another project all the same, and `status` says what is running (`job`)
- `disccraft-cli exec` and `run` save the changes to the project the script is in: after `file.saveAs` the new file, after `file.open` the opened one. They were written over the project named on the command line
- A project that cannot be opened says so in a dialog, with the file and the reason: it is not there, was saved by a newer DiscCraft, is damaged or is no project at all. Chosen in **File ▸ Open…** or given on the command line, nothing happened at all; for a recent project only the status bar behind the start screen said it. A project that cannot be saved (a full or missing drive, a write-protected folder) says so in a dialog too, also when a build was about to save it: the build does not start then
- A project file (`.dcproj`) dropped on the window is opened. It was taken for media, and the answer was that there was nothing to import
- A project moved to another folder before its files, opened and saved there finds them once they are brought along. The save forgot where they stood beside the project, so they stayed offline
- The temporary files made for a project that is not saved yet are taken away once they are no longer needed: when the project is closed, after they have come beside the saved one, or when it is not saved at all. The DTS sound taken out of a disc alone can be gigabytes, and all of it stayed in the computer's temporary folder for good. What another app saved there and the project does not have is kept, and a project recovered after a crash still finds its files
- The EffectCraft project of a menu (**Menu ▸ Create EffectCraft Composition…**) made before the first save comes beside the project too, with its PSD. It stayed in the temporary folder
- When a file cannot be put beside the project at the first save (a full drive, a folder that cannot be written to), a dialog says which, and a program that saves through the control channel or MCP is told in the answer (`leftBehind`). Nothing was said, and the project went on using the temporary folder
- After opening another project, a save in PhotoCraft of a menu that was opened from the project before no longer replaces the new project's menu of the same number, and nothing read or begun for the project before (pictures, waveforms, imports, dialogs) shows up in the new one
- **Edit ▸ Undo** of **Replace Asset…** also brings back the length, the pictures and the waveform of the file (they stayed those of the replacement), and an asset imported after an undone import no longer shows what the undone one had. The waveform of a sound edited in SoundCraft is drawn again
- Keyboard shortcuts no longer reach the window behind a dialog: Ctrl+M made a menu out of sight, also while a build ran
- **Transcode Now**, **File ▸ Render** and **Revert to Original** use the folder the build uses when **Location** is only a folder name and the project is not saved yet. They used one in the folder DiscCraft was started from, so the build transcoded everything again
- On a Linux desktop in another language than English, **New Project** starts in the desktop's own Documents folder (`~/ドキュメント` in Japanese, for example). As there is no folder named "Documents", it started in the home folder
- On Linux, a project, disc image, picture, PSD, subtitle file or color set saved under a name typed without its extension gets the extension of the type chosen in the dialog, as on Windows and macOS. A project saved as "Summer" was a file that **File ▸ Open Project…** did not list. **Text Script**, chosen beside the suggested name when subtitles are exported, now writes a text script; it wrote an SRT file. When a file of the full name is there already, the dialog comes back with it and asks before it is replaced
- On Linux and macOS, DiscCraft says so when no app opens a file (a menu's PSD, a disc label, an asset opened for editing, a file shown in its folder) or a web page from the **Help** menu. It said "opened" though nothing had opened, and on a Linux without `xdg-open` only "No such file or directory", as if the file were gone
- On a Linux desktop that has no file dialog for programs (a small window manager without xdg-desktop-portal and zenity), **Open**, **Save** and **Import** say so, and what to install. **Save** and **Import** said only "canceled", **Open** that the dialog "closed at once", and nothing seemed to happen
- Opening a project from Explorer while DiscCraft is minimized brings the window back with it; nothing was to be seen before. Opening the project that is open already leaves it as it is. It was read again, without its undo steps, or DiscCraft asked to save it first
- A name too long for its column is not cut between a letter and the sign above or below it (Thai, Hebrew and Arabic vowel signs, accents)
- More of Encore's keys work. In the Project Preview: 1 to 9 press the button of that number, Home, Insert and End are Title, Menu and the end action, Ctrl+← / Ctrl+→ go to the chapter before or after, and Ctrl+= / Ctrl+- change the size. Page Up / Page Down go from one chapter or clip edge to the next on the timeline, the arrows, Home and End choose slides and rows of the Project panel, and Alt+Shift+1 to 9 choose a workspace. Shift+Space (**Preview**), Shift+Ctrl+8 (**Set Poster Frame**), Shift+Ctrl+N (a new folder), Shift+Backspace (**Ripple Delete**) and Ctrl+. / Ctrl+, (zoom) did something else or nothing. All of them are in the manual's chapter on shortcuts
- A tool's key (V, A, T, Z and so on) works with the toolbar hidden too, and chooses the tool only for as long as it is held down
- Escape ends renaming a folder of the Project panel before anything is typed, too; the field stayed open
- In a small window (1024 x 600), on a scaled display and in Japanese, the fields, lists and buttons of the panels stay inside them. The lists of the Properties, Build and Styles panels, the Style buttons of the Character panel, the colors of a color set, a playlist's buttons and **Delete** of the Library panel ran out at the right, and **Browse…** showed as "Brow…"
- A long name no longer pushes other things out of sight: the tabs beside a viewer's, the length and the × of a slideshow's audio, **Reload** in the Metadata panel, the slides beside one without a picture. The reason the Monitor has no picture is shown in as many lines as it takes, and a message too long for the status bar is whole under the pointer
- Editing a large project is fluid. After every edit the disc's size, the project check and the transcode states looked into every media file again: with 300 files and 40 timelines that took about four seconds of processor time each time, now less than half a second. In the command-line program and for AI agents, which have no media cache, it was most of a minute
- **Preferences ▸ Memory** says what the hardware encoder really makes: two-pass H.264 too, and interlaced H.264 (1080i and standard definition) when the graphics card can encode fields. Only MPEG-2 and a video the encoder fails on go to the processor. It had said that all of these stay on the processor
- Long names in the Layers panel are shortened with “...”, as in the other lists, and shown whole under the pointer. They ran out of the panel, so what could be read of one looked like the whole name
- The next project of an evening opens as it is. Its first timeline had the length, the playhead, the zoom and the chosen chapter of the project open before (Delete then took off that chapter), and the lists stayed scrolled down. The Project Preview of the old project, its answers already from the new one, and the old build's error stayed on the screen
- Buttons copied in one project and pasted into another keep their look, and links only where they lead to the same item there; the status bar says when links were left out. They played whatever had that number in the other project
- The Timeline Viewer has the length of the new file after **Replace Asset…** (it kept the old one's), and the window no longer stands still while a long file on a slow drive is opened for it
- Files that go while a project is open are noticed, and followed when they come back: a USB stick pulled out, a network drive gone, a folder moved in Explorer. DiscCraft looks when its window comes to the front, and every five seconds while one is missing. It only looked when the project was opened: a missing film was first told by the build, and one that was back stayed offline until the project was opened again
- A photo, a Photoshop document or a film saved again in another application while the project is open is read again when DiscCraft's window comes to the front: the menus, the thumbnails and the preview show the new one. They kept the old picture until the project was opened again, though the disc got the new one; only files opened with Edit Original were followed
- A file that another program still has open (a recording being finished, a copy) is read as soon as that program lets go. It was taken for a file that cannot be read until DiscCraft was started again
- Dropping or choosing many files says how many could not be imported, and the first of them, and which files cannot be read as media. Such messages, and the one about missing files when a project is opened, stay in the status bar: “Media read” took their place at once
- With a missing or damaged file in the project, the status bar no longer shows the same technical error, in English, after every edit. It says once, in plain words, what is wrong with which file
- The full-screen picture of the Monitor's video output and of the Project Preview covers a display whose scaling is another than the main window's (a television at 100 % beside a notebook at 150 %). It was placed and sized by the main window's scaling, too large or too small, and moved over and over
- Long messages are shown whole in **Check Project**, **Build Failed** and the dialog of a project that could not be opened or saved, and in the lists of problems in the Build panel: they go on in the next line instead of running out of the window. The results of **Check Project** give the problem more room than the name (pull request #138 on GitHub, by Balrog57)

### Stability

- On Windows, a crash record (`crash-<day>.log` in the logs folder) now names DiscCraft's functions and source lines where it stopped: the symbol file `disccraft.pdb` comes beside `disccraft.exe`, in the installer and in the portable zip. Until now most of its lines read `<unknown>`. Inside the libraries DiscCraft uses (craft-libs and others) only the name of a nearby function shows. The Windows downloads grow by about 35 to 45 MB ([#104](https://github.com/mOqOm/DiscCraft/issues/104))
- On Linux, a project or disc image with a long Japanese name (about 80 characters) is saved and built. Saving the project failed with "File name too long": a folder there holds names of 255 bytes, 85 Japanese characters, and DiscCraft left no room for the name of its temporary file
- On Linux, DiscCraft keeps its temporary files in a folder of each user's own under `/var/tmp` (or under `TMPDIR`, when it is set). They were in `/tmp` under names that are the same for everybody: on a computer with several users, everyone but the first got "Permission denied" for menus opened in PhotoCraft, subtitles taken out of videos and SoundCraft and EffectCraft projects, and could read the first one's files. Many systems also keep `/tmp` in memory, which a long mixdown or render filled, and lose it with a restart
- The Linux packages (.deb, .rpm, Arch) bring everything the window needs: the X11 and Wayland libraries and the one for drawing, which DiscCraft opens once it runs. They asked for ALSA only, and on a desktop without one of the others (`libxkbcommon-x11`, say) DiscCraft ended before its window came up and did not say what to install. A Japanese font is now recommended, not required. Where a library is missing all the same (the AppImage and the `.tar.gz` use the system's), DiscCraft names it and its package in the terminal
- On Linux and macOS, the settings are kept in `~/.config/disccraft` when the variable `XDG_CONFIG_HOME` is set but empty, or is not a whole path. DiscCraft then made a `disccraft` folder in whatever folder it was started from, so the settings looked lost when it was started from another one
- A damaged project or subtitle file no longer ends DiscCraft or stops its window. A button or text whose size reads as tens of thousands of pixels took all of the computer's memory when its menu was drawn; a subtitle of hundreds of thousands of characters (a file whose line breaks were lost) took 10 seconds and 6 GB; a broken WebVTT file took minutes to read. A project that cannot be opened now says which file it is and what is wrong with it; choosing one in the Open dialog said nothing
- A picture or video whose metadata (XMP) is damaged or has tens of thousands of properties no longer stops the window when it is selected (20,000 took 9 seconds, 60,000 over 40)
- Making a disc image from a DVD folder whose IFO is damaged no longer fills the drive: one wrong address in it made an image of up to 8 TB of zeros. The build now stops and says which file does not fit, or puts the file where it belongs
- A damaged video that stops its reader no longer leaves the window or a build waiting for it forever
- A damaged or odd SVG drawing no longer ends DiscCraft or stops it: one with a pattern of 4,294,967,295 pixels, with patterns nested in patterns, or with a filter that takes minutes is refused, and the message says why
- A picture that says it is larger than DiscCraft takes is refused at once: more than 640 megapixels as a JPEG, a PNG or a TIFF, more than 200 as another kind, more than 65,535 pixels a side, and Photoshop and PhotoCraft documents of more than 8,192 pixels a side. It was read whole first: 18 seconds and 3.5 GB for a PNG that says it has 30,000 x 30,000 pixels
- When something inside an edit fails, DiscCraft no longer ends: the project goes back to what it was before that edit, and the status line says what failed
- A damaged sound file whose header says next to no samples a second, or hours of sound in some kilobytes, is refused at once. 96 KB of it became 7 hours of sound and 5 GB on the disc, and DiscCraft seemed to hang
- An EffectCraft project whose composition has a damaged length is refused. Its render wrote for up to 6 hours
- A video or sound file that cannot be read is named in the message, also where it said only "no suitable format reader found"

### Documentation

- The user manual is in one place now, a Markdown file per chapter with pictures of the screen (docs/manual/en). The old copy on one page (docs/user-guide.md) only leads there. The two environment variables for the hardware encoder's speed and for scaling on the graphics card are in chapter 18, and how a label file for DesignCraft is made on the command line is in chapter 15
- New checklist for proposing a change that keeps more sound or picture formats on a Blu-ray (UHD, HDR10+, Dolby Vision, Atmos, DTS-HD MA): the format references, commands to inspect a source and an authored image, what to compare on the output, and what was observed with alpha.28 (docs/bluray-format-qualification.md; 日本語 docs/bluray-format-qualification.ja.md; linked from manual chapter 16). Making UHD discs is still on hold (pull request #121 on GitHub, by Balrog57)
- The manual's names of panels and buttons and its menu paths match the screen again (**File ▸ New ▸ Slideshow**, **Show All Thumbnails** in the Flowchart's right-click menu, the speaker in the Timeline Viewer's track header, for example), and the list of shortcuts has three that were missing (Shift+Ctrl+V, Ctrl+J, Alt+Ctrl+B)
- Defaults, limits and behavior the manual gave wrongly are corrected: the first timeline, not the first menu, becomes the First Play; a menu's **Loop** is the seconds of video it uses (1 to 30); menu color sets can be saved as files; 99 chapters is the limit on a Blu-ray too; interlaced H.264 is made on NVIDIA cards that can encode fields
- New in the manual: which folders appear beside a project and what to take along when you move it to another computer (chapter 2), where `disccraft-cli` is on each system, with commands that can be typed as they are (chapter 20), and that a DVD's title lasts at least 0.4 seconds (chapter 22)

## 0.1.0-alpha.28 (2026-12-10)

### Picture quality

- MPEG-2 quality (DVD and Blu-ray MPEG-2) raised: the difference from the predicted picture is quantized more coarsely the finer the detail (the matrix travels in the disc's video). At the same bit rate the loss against the source is about 0.9 points smaller on average
- One-pass VBR MPEG-2 (DVD and Blu-ray MPEG-2; the default rate mode) shares the bits as two-pass does: a hard scene takes more of them than an easy one, and the video ends within about 1 % of its target size (it had ended up to 6 % under it). At the same size the loss against the source is about 0.9 points smaller on average (up to 2 points), half the gap to two-pass. Two-pass and CBR are unchanged ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- One-pass VBR MPEG-2 (DVD and Blu-ray MPEG-2) first looks quickly over the whole clip, so it knows how hard the pictures still to come are and keeps bits for a hard scene before it arrives. At the same size the loss against the source is about 0.8 points smaller again on average (up to 1.7 points), about 0.1 point from two-pass. The conversion takes about 1.5 times as long as before (HD video made into a DVD about twice as long, nearly as long as two-pass). Two-pass and CBR are unchanged ([#79](https://github.com/mOqOm/DiscCraft/issues/79))
- Blu-ray H.264 on the processor: in one pass an I picture is quantized by what its content costs the P pictures that copy it, and still detail can be quantized finer. Calm, detailed footage loses up to about 1 point less against the source in one pass (about 0.5 in two passes); busy footage is unchanged ([#71](https://github.com/mOqOm/DiscCraft/issues/71))

### Blu-ray

- H.264 at 24 fps no longer goes onto a 1080p23.976 Blu-ray as it is, 0.1 % faster than the format (nor 30 fps onto 29.97, 60 fps onto 59.94). Only H.264 of exactly the format's frame rate goes on as it is; the rest is converted (from pull request #52 on GitHub)
- The **Disc** panel of an HD Blu-ray has **Keep source video** (stop the build instead of converting a clip that cannot go on as it is) and **Reject audio truncation** (stop the build when sound after the end of the video would be left off). Both are off at first (pull request #52 on GitHub, by Balrog57)
- Importing from Blu-ray brings a Dolby TrueHD sound track in as an audio track of the Dolby Digital (AC-3) it carries (it was left out). A TrueHD track without Dolby Digital in it is left out, with that reason

### Menus

- Placing a library picture in a menu no longer uses another picture of the same name and size already in the project (pull request #51 on GitHub, by Balrog57)

### Sound

- 96 kHz Vorbis in Matroska / WebM from tools that stamp the first two packets alike no longer starts 128 samples (about 1.3 ms) late (since 0.1.0-alpha.27)

### Conversion

- Converting with the graphics card's H.264 encoder (NVIDIA, through Windows Media Foundation) could, now and then, end DiscCraft with an access violation just after a clip was finished: the encoder was released while one of its own work items was still queued. It is now released only after that item has run (0.2 s per clip)

### Reading video

- A 4:3 or 16:9 SD AVI (Motion JPEG, uncompressed or DV) opens with the pixel shape its OpenDML header gives, instead of square pixels, so it no longer needs **Interpret Footage…** ([#83](https://github.com/mOqOm/DiscCraft/issues/83))
- SD ProRes whose frames leave the color matrix unsaid (as ffmpeg writes it by default) now has BT.601 colors, as its file description says; green had come out darker and red and magenta pinker ([#84](https://github.com/mOqOm/DiscCraft/issues/84))
- An MP4 or MOV cut short plays to the last picture it holds, including the pictures the decoder was holding back, and a fragmented one cut inside a fragment (PCM sound too) now opens, as long as what it holds ([#85](https://github.com/mOqOm/DiscCraft/issues/85))

### Documentation

- The picture and sound quality comparisons are one document (docs/quality.md; 日本語 docs/quality.ja.md)
- The picture quality comparison's MPEG-2 figures and DVD pictures are measured again with this version's conversion. Every row is better, and every DVD and Blu-ray MPEG-2 row beats ffmpeg's best settings
- The picture and sound quality PDF has a front page with its contents. The pictures in "Looking at the pictures" are shown one by one, each under what it is (the source, DiscCraft, ffmpeg defaults, ffmpeg best) and its figure, and each heading's part starts on the next page when it does not fit, so tables are not split
- The sound quality comparison has a table of the sound formats of DVD and Blu-ray with what DiscCraft makes, puts in as it is and cannot do for each, and a comparison of LPCM when PCM is chosen (−0.3 % for 44.1 kHz sound, 0 % for 24-bit sound, 48 kHz 16-bit sound the same as the source)
- The open issues and planned work moved to GitHub [Issues](https://github.com/mOqOm/DiscCraft/issues), one per item (in English and Japanese, with status and area labels; what is not planned is a closed issue marked "not planned"); docs/open-issues.md and .ja.md are gone

### Dependencies

- FilmCraft is FilmCraft itself again, not a fork: every fix the fork carried is merged upstream (Matroska PCM, FLAC and Vorbis placement #5682 / #5685 / #5717, H.264 4:2:2 and 10-bit #5761, AVI pixel shape #5816, SD ProRes colors #5817, MP4 / MOV cut short #5818 / #5827)
- craft-libs from its fork with two more media reader fixes sent upstream: VCD MPEG-1 program streams (#7300) and fragmented MP4 cut short (#7302)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. DTS-HD LBR sound is not imported; of Dolby TrueHD, the Dolby Digital it carries is
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, and MBAFF in 1080i H.264 with ffmpeg and NVIDIA's hardware decoder; not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.27 (2026-12-09)

### Sound

- Converted sound of five to eight channels (5.0, 5.1, 6.1, 7.1) now stays 5.1: Dolby Digital 3/2 with LFE at 448 kbit/s, on DVDs and Blu-rays. 5.0 gets a silent LFE; 7.1's back and side surrounds, and 6.1's back centre, go into the surrounds at −3 dB. A DVD title set to PCM gets six channels of LPCM (4.608 Mbit/s). Menu and slideshow sound stays stereo
- To turn 5.1 sound that an earlier version converted to stereo into 5.1, use **Revert to Original** on its source
- Vorbis sound in Matroska (`.mkv`) and WebM was shifted a little from packet to packet (0, 16 or 32 samples at 48 kHz), a rough tone. Fixed: it now matches ffmpeg's decode (FilmCraft's fork; upstream pull request #5717)

### Reading video

- H.264 in 4:2:2 and in 10 bits (High 4:2:2 and High 10, as some cameras record 10-bit 4:2:2) now shows its picture (8 to 10 bits, 4:2:0 and 4:2:2, interlaced too; MP4, MOV, MKV, TS). Before, it was imported but showed no picture. DVDs and Blu-rays get it converted to 8-bit 4:2:0 (forks of craft-libs and FilmCraft; upstream pull request craft-libs #7041)
- VP8, VP9, AV1, ProRes, Motion JPEG, PNG, FFV1, uncompressed and DNxHD video whose file gives its pixel shape (aspect) was treated as having square pixels, which put black bands above and below a 4:3 SD picture. Fixed (preview, conversion and motion menu backgrounds)

### Files cut short

- A Matroska file cut short (a copy or a download that stopped) opened at the length its header gives, the picture frozen and the sound silent after its content ended. It now opens as long as its content
- Converting an MP4 or MOV file cut short (a download that stopped, or a fragmented MP4 whose recorder stopped) failed with an error at the cut. It now opens as long as its content and converts up to the cut (the picture can stop a little before it: FilmCraft #5711)
- Converting an AVI whose recording stopped, or that is cut short (uncompressed video), failed with an error at its last, cut frame. It now opens as long as the frames the file holds whole
- A FLAC file cut short, and a Matroska file of sound alone cut short, opened at the whole recording's length from their headers, silent after the cut. They now open as long as their content

### Picture quality

- 1080i H.264 converted on the processor is now coded with MBAFF too: a frame whose fields move apart over much of the picture stays a field pair, and every other frame codes each pair of macroblocks as a frame or as fields, whichever costs less. About 0.5 dB better on a still background with a moving part, 0.02 to 0.07 dB where the camera moves. Those frames take 1.4 to 2 times as long to encode (craft-video's fork; upstream issue #7058 and draft pull request #7059)

### Documentation

- The picture-quality and sound-quality comparisons come with the release as one PDF per language (the sound after the picture, from a new page)
- Known issues: added what was reported to FilmCraft (reading VCD MPEG-1 #5699, AVI pixel shape #5708, the colours of SD ProRes that gives no colour matrix #5709, the last pictures of a cut MP4 / MOV #5711) and the upstream pull requests of the fork fixes above

### Dependencies

- craft-libs from a fork with H.264 4:2:2 and 10-bit decoding (#7041) and MBAFF for 1080i H.264 (#7059) added
- FilmCraft from a fork with H.264 4:2:2 and 10-bit, and the Matroska / WebM Vorbis sound placement fix (#5717), added

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, and MBAFF in 1080i H.264 with ffmpeg and NVIDIA's hardware decoder; not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.26 (2026-12-09)

### Sound

- AC-3 (Dolby Digital) conversion sounds far better. At 192 kbit/s stereo the loss against the source went from −29 % to −0.6 % on average (ffmpeg's AC-3: −1.8 %); a quiet piece that lost 51 % now loses 0.2 %. Short transforms only where a sound starts, stereo coded as sum and difference, dither for bands left with no bits, a wider band at higher bit rates (work on craft-libs' craft-audio, used from a fork). Mono at 96 kbit/s uses the same encoder
- Sound not at 48 kHz (a CD's 44.1 kHz, DV's 32 kHz and so on) lost treble when it was made 48 kHz (for 44.1 kHz sound, 1.4 dB off 8 to 12 kHz and 4.9 dB off 18 to 20 kHz); fixed. Linear interpolation between two samples gave way to band-limited interpolation (scoring the same as ffmpeg's soxr at its highest precision). It applies to converted sound files, the sound of videos and the monitor
- Converting 5.1 or 7.1 sound threw away the surround channels when it was made stereo; fixed. The surrounds are mixed into their sides at −3 dB (ITU-R BS.775's Lo / Ro; the centre at −3 dB too, the LFE left out). The monitor plays it the same way
- Converting 16-bit sound (FLAC and others) made every sample above half scale 1 smaller; fixed. The values come through as they were
- Projects built with an earlier version get their AC-3 made again by the new encoder at the next build (quick: the converted sound is used as it is). For the 48 kHz, surround and 16-bit fixes to reach a source converted before, use **Revert to Original** on it
- Matroska (.mkv) PCM and FLAC sound had small overlaps and gaps at the joins of its blocks (for PCM every 64 ms at 48 kHz); fixed (FilmCraft's fork; upstream pull requests #5682 and #5685)

### Picture quality

- Blu-ray H.264 (CPU) quality raised again. From HD video, 8 Mbps (two passes) went from −9 % to −7.4 %, and 25 Mbps is −1.4 %. With this DiscCraft matches or beats ffmpeg's slowest settings on every row of the picture-quality comparison
- One-pass H.264 shares bits between P and B pictures by the GOP's real order

### Checking discs, and DVDs made by other tools

- `disccraft-cli check-disc` checks the structure of a built disc (a folder or an ISO): it lists broken references and ranges, and fails on errors (from GitHub #47)
- The same check runs when the preview of a built disc opens and on **Simulate**; the Build panel's **Result** shows how many problems of which kinds (**Copy Report**)
- DVDs made by other tools (Encore CS6, BurnSmith and others) open in the check and the preview: IFO values anywhere in the specification's range, a VMGM without video, title-set menus (VTSM), cell commands, the karaoke category (from GitHub #41)

### Menus and projects

- Check Project warns about buttons the arrow keys cannot reach, and about menus that only lead to other menus (a viewer cannot leave them) (from GitHub pull requests #39 and #40)
- Three menu presets in the library's General set: Marquee, Chapter Strip and Language Selection (from GitHub pull request #43)
- **Same as Source Frame Rate** on a video asset's right-click menu in the Project panel: sets the HD Blu-ray video to that source's frame rate (from GitHub pull request #44)
- One action (importing several files, for example) is one **Edit ▸ Undo**

### Subtitles and disc formats

- Subpictures: each field is read up to its own end, and a unit is written at an even size
- VobSub: each subtitle takes only the units that start between its own position and the next entry's (with a damaged .sub, the next subtitle showed at the time before it). A cut unit is no longer joined to the head of the next one
- Blu-ray PGS moved to DVD subtitles: overlapping objects are blended by their transparency (a subtitle under semi-transparent pixels was lost), and the total of an epoch's object pixels is bounded
- UDF: the numbers of Blu-ray's reserve volume descriptors, the order in a file entry's parent position, and DVD ROM content at 4 GiB − 1 byte follow the standards
- The system header of a DVD's NAV packs follows H.222.0 (the same bytes as Encore's VOBs)
- The preview of an MPEG-2 source no longer shows the B pictures after a splice (broken_link) that cannot be decoded right

### Reading sources

- DVCPRO HD (SMPTE ST 370, 1080i and 720p) is read
- Importing from Blu-ray: an Ultra HD Blu-ray's HEVC playlist shows **HEVC video (Ultra HD Blu-ray) is not imported** in the list, and importing it is refused for that reason (from GitHub pull request #46)

### Documentation

- A sound-quality comparison (English and Japanese), also as PDFs with the release: AC-3 conversion and the conversion of sound not at 48 kHz, against the source and ffmpeg (Google's ViSQOL)
- The picture-quality comparison (English and Japanese) comes with the release as PDFs. "Looking at the pictures" puts the source, DiscCraft and ffmpeg side by side on CC BY 4.0 footage (SVT's Open Content Video Test Suite 2022)
- Playback compatibility: how to check menus in other players, and the results from GitHub #41
- Known issues: interlaced H.264 described as it works now (only per-macroblock switching, MBAFF, is left)

### Dependencies

- craft-libs and PhotoCraft at their 2026-12-08 main (the fork keeps the fixes of pull requests still open and the AC-3 work). egui at c4550042
- FilmCraft from a fork with the Matroska sound placement fixed (the pull requests above)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. The playlists of an Ultra HD Blu-ray (HEVC) are not imported. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either)
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.25 (2026-12-06)

### Picture quality

- DVD and Blu-ray MPEG-2 conversion reworked: coefficient levels chosen by bits and error (trellis quantization), the number of B pictures chosen by the picture's motion, a B picture's two motion directions refined together, open GOPs for the regular GOPs of a DVD (the GOPs at chapters and layer breaks stay closed), and two passes that land right on the target bit rate
- Two-pass VBR coded I pictures the coarsest and B pictures the finest; fixed. One-pass VBR did not use its target bits; fixed too (with the same nonlinear quantizer as Encore)
- **Use Maximum Render Quality** now resizes with a sharp filter (Lanczos) and is on by default (for the assets of existing projects too). HD video made into a DVD comes out much clearer for a few percent more time. Slideshow photos and menu backgrounds and pictures are scaled down with the same filter
- Interlaced video made progressive (720p, 1080p, film DVDs and so on) is deinterlaced by the motion seen in the frames around it: no comb-like stripes where things move
- Interlaced video whose height changes while it stays interlaced (1080i to DVD, 480i to 1080i) is made into pictures at its two fields' moments, resized, and put back into fields. Fine detail stays where nothing moves
- Interlaced MPEG-2 chooses frame or field DCT and prediction for each macroblock by the actual error and bits
- Blu-ray H.264 (CPU): the drop in quality at the start and right after each I picture is fixed, and two passes, quantization, the macroblock tree and a B-pyramid raise the quality. In 1080i, frames with motion are coded as field pairs
- Measured on detailed, hard-to-compress live action (the drop from the source taken as 100 %): a 7 Mbps DVD from HD video went from −14 % before this work to −4.5 %, a 7 Mbps DVD from 1080i video from −22 % to −12 %, a 1080i Blu-ray from SD 480i from −62 % to −30 %, and Blu-ray H.264 (8 Mbps, 2-pass) from −21 % to −9 % (Encore CS6 with the same settings: −12 %). DVDs and MPEG-2 Blu-rays match or beat ffmpeg's slowest, best settings
- 16:9 sources of DVD size were scaled again, with black added above and below, when only their way of counting pixels (704 or 720 wide) differed; fixed
- Interlaced H.264 in MP4 / MKV with the bottom field first was taken as top field first; fixed

### From testers' reports

- Joining Matroska (.mkv / .webm) videos made a clip about 5 s longer at the end; fixed. With sound longer than the picture, or times that do not start at 0, the whole file's length was used instead of the picture's
- Stalls while working on the timeline: with MPEG-2 sources that go on the disc as they are (.mpg / .m2v and so on), making a timeline, adding a clip or trimming read the whole file each time (about 2 s for 400 MB, some 20 s for 4 GB). It is now read once in the background when the file is opened, and the result is kept. Stopping playback also waited for a player still opening a long file; fixed
- A pause of about 0.3 s after every edit is gone (the capacity estimate, the check and the transcode status are worked out in the background)
- A rewritable disc that holds data (BD-RE and the like) is erased first when it can be, and the room on a disc written over also counts the capacity the drive reports (not yet tried on a real BD-RE)

### Reading sources

- In Matroska files of formats DiscCraft decodes itself (FFV1, PNG, H.263 and so on), about half the frames showed the frame before them at 29.97, 23.976 and similar rates; fixed
- FFV1, H.263 and Theora sources are read in the colors their container states (Matroska, MP4 / MOV: BT.709 or BT.601, and the range)
- Conversion inside an NVIDIA graphics card (when turned on in Preferences) now also takes H.264 and HEVC in transport streams (.m2ts / .ts / .mts), and interlaced sources going to 1080i of the same height and rate

### PSDs and menus

- A PSD or layered picture is read once until its file changes (it was read again for every subpicture made)
- The window keeps going while a PSD is read for importing, placing, or after editing in PhotoCraft (the status bar says "Reading ‹name›…")

### Building and jobs

- A build that is stopped or fails leaves no half image under the image's name and keeps the image an earlier build made. When writing an ISO / DDP image fails, the work folder beside it is removed too
- A disc folder whose ROM content copy ended part way does not look finished
- **Simulate** works with ISO and DDP images too
- A project's transcode cache follows it when **Save As** saves it under another name or place (during a build, once the build ends). The cache of a project not saved yet is taken over at the first save
- A build does not start while Transcode Now or Render runs. An update waits until builds and transcodes are done. Closing, opening or creating a project while a job runs asks whether to stop it first. **File ▸ Exit** closed even while a disc was being written; fixed

### File names

- With long names near 255 characters, the names added to them (`.files` and so on) overflowed and builds or saves failed; fixed
- An output path that is a file or folder of the same name, or a name ending in a period or space, is refused before the build, naming it
- A volume label made from a Japanese name keeps its Japanese on UDF, and on ISO 9660 becomes readable, with full-width letters and digits turned into ASCII (`DISC_<date>` when nothing is left). The same goes for ROM content's ISO 9660 names
- ROM content names too long for the disc (128 or more Japanese characters) are refused before any conversion starts, naming the file

### Stability

- Reading damaged files could crash; fixed for DV (a frame whose header names the other system), VobSub .idx files (huge times, stream numbers, positions) and PGS picture sizes. Reading a VobSub with many timestamps could stall for over a minute; fixed
- Places that could make conversion on an NVIDIA card crash now and then were fixed (the decoder's surface count after a repeated sequence header, and when the driver is unloaded)
- Past 800 clip pictures on the timeline, the least recently drawn are dropped instead of all of them
- Tests now feed large numbers of damaged sources, subtitles, disc structures and project files; the three crashes above were found this way

### Documentation

- The manual (chapters 5, 14, 18, 23, 25 and 26) and the user guide: the default and the filter of Maximum Render Quality, interlaced video, what the graphics card converts, the reading notice, and the questions asked while a job runs

### Dependencies

- craft-video / craft-media / craft-audio come from the fork with the H.264 encoding work (craft-libs pull requests #5351 and #5470, and the update of #2537). winit is now the version paired with egui (the Linux build had stopped)

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Open GOPs on DVD and the B-pyramid in Blu-ray H.264 have been checked with ffmpeg and software players, not yet with hardware players
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Reading a PSD can take a few seconds on a busy machine (on PhotoCraft's side; reported). The window keeps going meanwhile
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.24 (2026-12-04)

### From a tester's report: Blu-ray pop-up menus

- The first time a Blu-ray pop-up was opened in the Project Preview, the picture stopped for almost 2 seconds. Fixed (the pop-up's pages are made ready ahead, apart from the screen)
- After a report that opening the pop-up in PowerDVD, playing the ISO, stopped the video for a moment, a Blu-ray is now made as Encore CS6 makes it: the playlist's audio mixing flag, `id.bdmv` in the `CERTIFICATE` folder, the button chosen when a pop-up turns its page, the menus' language, the clips' times (starting at 600 seconds), the clip information's empty extension data, the video fields of `index.bdmv`, and the resume flag of every movie object
- In titles longer than 99 minutes, the video clock (PCR) went back to 0 partway. Fixed (it could disturb the playback of long films)

### Build intermediate data

- For a saved project, converted assets are kept beside the project file in `<project name>.cache` (a folder each for DVD and Blu-ray). The destination gets only the disc, and folder and ISO builds use the same conversions. An existing project converts again at its first build (a project not saved yet keeps them in `disccraft-cache` at the destination, as before)
- When a build goes through, the conversions it did not use (made before a setting changed, or of assets taken out of the project) are removed from the cache. Nothing is removed from a shared cache named with `--cache`
- Once an ISO or DDP image is written, the `BDMV` / `VIDEO_TS` folder it was made from (as large as the image) is removed
- The Monitor's **Open Build Output** plays an ISO or DDP image by reading inside it
- Small caches kept in the temporary folder lose what has not been used for a month

### Screen

- While the Monitor did not show a timeline, every Enter that committed a field and every arrow key pressed outside one put "preview.key: preview is not open" in the status bar. Fixed. With the preview open, too, the Enter that commits a field no longer reaches the remote
- Each new window of a PSD menu read the PSD's layers again, which took several seconds or more for a large PSD. They are read once and kept
- Library ▸ **Add Items from Files…** did not turn the files into items while the Library tab was hidden behind another tab of its dock, until the tab was brought back. They are taken in while it is hidden

### Quality

- The tests that operate the window by themselves reach further (text and pictures of a menu selected, dragging the menu tools and routes, dropping files, confirmation dialogs, writing metadata and more). The three screen problems above were found by them
- The tests no longer leave anything in the temporary folder

### Documentation

- Manual (13.2, 14.6, chapter 25) and user guide: previewing a built image, where converted assets are kept and how they are tidied, the folder next to an image

### Dependencies

- craft-libs to its version of 2026-12-04 (it includes a fix to the end code of program streams), and egui with it

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- Writing to a rewritable Blu-ray (BD-RE) that holds data can stop with "not enough space" instead of erasing it first (a tester's report; to be fixed in the next version)
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Importing a PSD while a build or a transcode runs in the background can take a few seconds (PhotoCraft's reading of a PSD slows down on a busy machine; reported to PhotoCraft)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.23 (2026-12-03)

### From a tester's report: a crash

- In the results of **Check Project**, opening the "n errors" of an item with two or more problems crashed DiscCraft (0.1.0-alpha.21 and alpha.22). Fixed

### Locations

- A relative path such as "discs" in a new project's **Location** was made in the folder DiscCraft was started from (such as a shortcut's working folder). It is now made inside your Documents folder
- The same happened with a relative path in the Build panel's **Destination**. It is now made inside the folder of the faint-text location (next to the project)

### Screen

- With the Disc and Properties panels' columns collapsed to icons and both opened, their two First Play pick whips were taken as one control. Fixed

### Quality

- New tests operate every control of the window by themselves, for each of 8 kinds of selection (a PSD menu with pages among them): click, double-click, right-click, drag, keys and the wheel. Others give every automation command hostile values. The location and pick whip problems above were found by these tests

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Importing a PSD while a build or a transcode runs in the background can take a few seconds (PhotoCraft's reading of a PSD slows down on a busy machine; reported to PhotoCraft)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.22 (2026-12-03)

### From a tester's report: fields and undo

- The **Name** and **Button text** in Properties are applied with Tab or a click elsewhere, without Enter (until now they were lost unless Enter was pressed). Selecting another button or item at once still gives the text to the one you were typing for
- Once Enter applies a field, the field lets go of the keyboard and Ctrl+Z undoes the change (until now it only took back the text in the field, and the change could be undone only from the Edit menu). After Tab moves to the next field, Ctrl+Z / Shift+Ctrl+Z are Undo / Redo as long as nothing is typed there. After an undo the Name and Button text fields show the value as it is again
- With the Japanese input method, the Enter that confirms a conversion does not apply the field (the next Enter does)

### Converting on the graphics card (NVIDIA)

- With **Use the hardware encoder for HD H.264** (Preferences ▸ Memory), an NVIDIA card converts HD H.264 and HEVC (10-bit too) from MP4 / MOV / MKV on the card from decoding to encoding (the pictures do not come back to the processor). Converting 4K HEVC (10-bit) to 1080p goes from about 20 to about 400 frames a second
- Video of another frame rate, shapes that need black bands, 1080i discs, rotated video from a phone held upright, and HDR (HLG / PQ) and BT.2020 video are converted on the card too

### Importing from Blu-ray

- A Blu-ray's subtitles also come into a DVD project (as the DVD's four-color subpictures on the disc)
- A Blu-ray's DTS sound (DTS-HD as its core) is imported too and goes onto DVD and Blu-ray as it is
- A DVD could not be built from titles imported from an SD MPEG-2 Blu-ray: fixed

### Menus and PhotoCraft

- A button made from a PSD and moved, resized, turned or mirrored in DiscCraft takes that place and orientation in the PSD opened in PhotoCraft too (it stays that way when saved and read again)

### Automatic routing

- Encore's automatic routing was measured on 81 new pages (thumbnail grids with navigation, lists, two columns, circles, scattered buttons and more) and matched. The pages measured before (245) all still match. For example, a line put out by another button takes every line of the page with it, a row or column of only two buttons is a line only when one of them also lines up the other way, and a list lined up by its right or bottom edges is a column too

### Disc details

- Four details of the disc image (ISO) standards fixed (the UDF terminating descriptor, ISO 9660 names without an extension, files over 1 GiB, the UDF 2.50 metadata limit)
- Blu-ray subtitles and menu pictures of certain sizes made a segment over the standard's limit: fixed

### Screen

- The project check's problems are shown in the screen's language (18 kinds came in English)
- The folders used before for **Location** in New Project are in the **▾** menu beside the field (the list spread across the row and squeezed **Browse…** to "…")
- Screen readers read a tooltip's text as the description of its control

### Documentation

- The manual carries every word of the screen (buttons, choices, tooltips, messages, the check's problems)
- Manual (3.7, chapters 9, 19 and 26) and user guide: applying names and button text, Ctrl+Z after a field, turned PSD buttons, the ▾ for Location

### Libraries

- The Craft libraries (craft-libs, FilmCraft, PhotoCraft, EffectCraft, SoundCraft) brought up to their 2026-12-02 versions

### Known limitations

- Importing from Blu-ray reads only discs without encryption. Dolby TrueHD and DTS-HD LBR sound are not imported
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus of shapes not measured, automatic routing can still go elsewhere than Encore's (the finer choices in circles and scattered layouts, for example)
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.21 (2026-12-02)

### Blu-ray pop-up menus

- Pop-up menus go on the disc the way Encore puts them there: the pop-up sits in a small clip of its own that the player loads before the title plays. The remote now brings the pop-up up when the title is played from a chapter, after a pop-up button jumps to a chapter, or when it resumes (until now only when the title was played from its start)
- How it was checked: its structure was compared with the Encore disc a tester sent, and the Blu-ray playback library libbluray loads the pop-up and selects its default button when the title is entered at chapter 3

### Documentation

- Manual (16.1, chapter 23) and user guide: the pop-up appears wherever the title is played from, and what to check when the remote does not bring it up

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.20 (2026-12-01)

### Interface and themes

- Themes (**Edit ▸ Preferences… ▸ Interface**): the appearance (System / Dark / Light) and a dark and a light theme (DiscCraft (Encore) or the themes the Crafting Apps share). The choice is shared with the other Crafting Apps
- Every color on screen follows the theme (timeline headers, the Flowchart, scroll bars and the rest)
- Drop-down lists, check boxes, radio buttons, buttons, number and text fields, color wells, tabs, context menus, dialogs and tooltips are now the same components as in the other Crafting Apps. Dialogs take Enter to confirm and Esc to cancel, and keyboard focus stays inside them

### Behaving as Encore does (tester reports)

- Copying and pasting a button carries its effects, text formatting, subpicture, PSD button set and name with it (its shape used to break)
- The Menus panel lists each menu on one row (no row per page); the button list below shows the buttons of every page with their page numbers
- Each timeline can have its own pop-up menu (**Pop-up Menu:** in the Properties panel). On Blu-ray, a pop-up did not appear with the remote unless the remote menu was the pop-up; fixed. The check warns about a pop-up no timeline opens
- An empty timeline can be made without choosing a video and filled later (**Timeline ▸ New Timeline** and the like). A video with sound goes in as video. A timeline left empty is an error in the check
- Sound dropped on an audio track is placed right after the last clip, not at the pointer (it could end up a frame off the video's cut)
- A timeline's chapter marker dragged out of the timeline and dropped on a menu button links that button to the chapter

### Project Preview

- The window now behaves as Encore's: it is the size of the disc's picture, cannot be resized or maximized, and zooms 100% or 50% (an HD Blu-ray shows at 1920 × 1080). It shrinks to fit when the screen is too small
- Maximizing or resizing the window no longer makes playback heavy

### Memory

- MPEG-2 video elementary streams (.m2v) are no longer read into memory whole: previewing a 5 GB title takes about 1.6 GB instead of about 7 GB
- Sound files (AIFF, AAC, MP3, MP2, AC-3, FLAC, Ogg Vorbis / Opus) are decoded as they are played instead of whole when opened: a 10-minute stereo file takes a few MB to a dozen instead of about 300 to 450 MB (FLAC about 60 MB). In one project with long soundtracks, memory right after opening went from about 2 GB to about 0.5 GB

### AI agents and command line

- Controlling a running DiscCraft (`disccraft --control`) now uses the mechanism the Crafting Apps share: it can send clicks, drags, wheel turns, keys and text, and open the Project Preview and press its remote. Use `disccraft-cli mcp --bridge` from the same version

### Dependencies

- craft-libs, FilmCraft, PhotoCraft, EffectCraft and SoundCraft brought up to date
- craft-libs' sound decoder (craft-audio) now comes from the same fork as the video crates, with fixes for an Ogg Vorbis seek that landed half a block late and an Ogg Opus seek that was inaccurate just after it (sent to craft-libs as pull requests)
- NOTICE now lists symphonia (MPL-2.0, unmodified), which decodes FLAC

### Documentation

- Manual: themes (chapter 18), copying buttons and empty timelines (chapters 6 and 9), a timeline's pop-up menu (16), dragging chapter markers (17), the preview's zoom (13), the check (12) and the glossary

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.19 (2026-11-29)

### Project Preview

- It can be shown full screen on another display. The screen icon at the left end of the control bar chooses **In This Window** or **Full Screen on Display n**. The control bar stays in the preview window; the arrow keys and Enter also work on the full-screen side, and Esc comes back
- It shows the disc's quality. A video already transcoded by a build or **Transcode Now** (a DVD's MPEG-2, an HD Blu-ray's H.264) is played; one not transcoded yet is made from the source as before, and the screen says which it shows
- On an interlaced disc (DVD, SD Blu-ray, 1080i) each field is shown on its own, 59.94 / 50 a second. The movement is the disc's, and no comb-like stripes appear
- The autosave read its folder on every frame, which could make playback uneven: fixed
- During playback, the parts beside the Monitor's time code shook: fixed (the digits now have the same width)

### Saving work and starting

- Autosave, and recovering the work after DiscCraft ended unexpectedly (Preferences ▸ General ▸ **Autosave**; every 10 minutes at first). The next start asks whether to bring back the unsaved work
- A log file and a record of unexpected ends (**Help ▸ Reveal Log Files…**)
- Double-clicking a project while DiscCraft is running opens it in that DiscCraft instead of a second one

### Conversion

- DVD conversion is faster: pictures are made without going through RGB, alongside the decoding, and the MPEG-2 motion search is lighter. A DVD from HD sources is 1.2–2.6 times as fast (a 4K source 67 → 177 frames a second, 1080p 208 → 442, 1080i 155 → 294). The quality is unchanged
- The hardware encoder (HD H.264) can weigh speed against quality (Preferences ▸ Memory ▸ **Hardware encoding**: Best Quality / Balanced / Fastest). Balanced, the default, is about 1.4 times as fast as Best Quality with nearly the same picture
- Pictures can also be scaled and converted on the graphics card (Preferences ▸ Memory; off by default). It is faster when a small source is enlarged to HD (12–26 %)

### What can be imported

- DV inside MXF
- DV's field order is read from the marks in its frames

### AI agents and the command line

- The running DiscCraft window can be driven from outside: start it with `disccraft --control <PORT>`, and `disccraft-cli mcp --bridge 127.0.0.1:<PORT>` runs commands, inspects the project and takes pictures of the window. Only this computer can connect, and only with the matching token
- **Changed:** `disccraft-cli mcp` does not start without the folders its tools may read (`--automation-read-root`) and write (`--automation-write-root`). Commands that name a file outside them, and projects that refer to one, are refused. Add these two arguments to an existing MCP registration
- The command line's environment variables `DISCCRAFT_HARDWARE_SPEED` (`quality` / `balanced` / `speed`) and `DISCCRAFT_GPU_CONVERSION=1`

### Security

- When PhotoCraft or DesignCraft was not found and a source or label was opened in its default app, a file with `&` in its name could run a command: fixed. Programs and scripts are not opened
- NVIDIA's encoder DLLs are loaded from the system folder only
- The tools that make the Linux AppImage are checked against fixed hashes before they are used
- A place to report vulnerabilities (SECURITY.md)

### Libraries

- The list of licenses that may be used is now ArtCraft's

### Documents

- The manual: full-screen and disc-quality preview (chapter 13), autosave and the hardware encoder's speed (chapter 18), driving the running DiscCraft and the folder limits (chapter 21)
- The development tools (`cargo xtask`) are published too

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.18 (2026-11-28)

### Interface

- The interface's typefaces are the other Crafting Apps' now: Inter at 12 px for Latin text (until now Encore's Tahoma at 11 px and MS UI Gothic), and the system's Japanese interface face (Meiryo UI and the like) for Japanese. The Project panel's columns are a little wider so that a duration is not cut off
- Panel docking and the menu bar run on the other Crafting Apps' new interface framework. A floated panel is an OS window, as in Encore, and can go outside the main window or onto another monitor (dragging its tab into a group docks it again). The tabs of a floated window also get the grip, the viewer's list of items and the outline of the panel in use. Switching to another app closes an open menu
- A viewer tab's ▼ has **Close** / **Close All** and the items opened in that viewer. **File ▸ Close** (Ctrl+W) does what ▼ **Close** does. A tab can also be dragged from its ▼ box
- The open and save dialogs are the other Crafting Apps' and no longer hold up the window while they are shown. Choosing **Save** when a project with unsaved changes is closed asks where to save, saves, and then closes
- Settings are kept in a `config.toml`, as the other Crafting Apps keep theirs: a write cut short leaves it intact, and the previous contents are kept as a backup. An older version's `workspace.json` is taken over at the first start and left in place
- **Help ▸ Check for Updates…** asks GitHub for a newer release and offers it. **Download** opens the release's page; a copy installed from the Linux AppImage, .deb, .rpm or Flatpak is replaced with **Update and Restart**. With **Edit ▸ Preferences… ▸ General ▸ Check for updates at startup** it checks at every start (off at first; DiscCraft contacts GitHub only then)

### Links and the pick whip

- The pick whip works as in Encore: a line runs from the handle to the pointer, gold over a destination it can link to and red where it cannot. Esc stops it, and it scrolls at a panel's edge. While dragging, the field it came from has a gold outline. It can be dropped on the Project panel, a flowchart box, a button in the Menu Viewer and a chapter marker
- Asset fields such as a background video, and the slideshow's audio list, have a pick whip too
- A link field's list has a heading for each kind, a mark on the current destination and a filter field. The ▶ menu has Cut / Copy / Paste / Delete, a submenu for each item, **Link Back to Here**, Last Menu, **Resume**, Stop and Specify Link…
- New link **Resume**: from a menu button or a menu's end action, it goes back to where the title was when the menu was shown (in the DVD Project Preview as well). The project check says so when it is used in a menu no title shows
- History names what was linked to what
- Dragging a box in the flowchart leaves the box where it is and draws a line, as in Encore, and links to where it is dropped; dropping the disc sets the first play. Dragging a button's route marks the button it will go to

### Menus

- A PSD button set is flipped and rotated with its button
- PSD layers above the button sets (a shadow or frame over the whole menu) are drawn over the buttons

### Blu-ray

- Parental levels are written to Blu-ray as well. A chapter's alternative video (versions for each age) works on Blu-ray, and the preview of a built Blu-ray shows the version for the level
- A playlist plays its items' titles one after another, so each title's parental level and age versions apply. The chapter keys go to a timeline's chapters, and chapter playlists play in their order. The preview of a built Blu-ray shows a playlist's item as that title
- VobSub (DVD subtitles) become Blu-ray subtitles (PGS). Forced subtitles stay forced
- 2.1, 4.1 and 6.1 channel WAV goes onto the disc as LPCM instead of being converted to AC-3
- Full-range and BT.601 HD H.264 is converted instead of being used as it is (players would show black and white at the wrong levels)
- 1080i H.264 can be encoded on an NVIDIA GPU (Blackwell generation); other GPUs leave it to the processor as before

### DVD

- Blu-ray subtitles (PGS) in an MKV become DVD subtitles

### What can be imported

- Subtitles inside a video: MP4 / MOV text subtitles, and VobSub in MKV and MP4. A VobSub without a color table gets default colors
- Subtitle files: ASS / SSA (Shift_JIS too), SCC, MCC, EBU STL, TTML / DFXP and SAMI
- Video: FFV1, H.263, Hap, 10-bit RGB (r210 / R10k), Theora (MKV and `.ogv`), PNG frame video and 3GP
- Sound: Dolby Digital Plus (E-AC-3) `.eac3` / `.ec3`. An `.ac3` that holds E-AC-3 is converted to AC-3 for a DVD
- A file's kind is told from its contents, not its name

### Project check

- A timeline in a playlist is no longer reported as unreachable (playlists, chapter playlists and slideshows are followed too)

### Automatic routing

- In the seven sets of Encore menus that are measured, every automatic route now goes where Encore's does

### Conversion

- SD, full-range, 10-bit and 4:2:2 sources also go to the encoder without a trip through RGB (a hardware encoder no longer waits)

### Command line

- The MCP server of `disccraft-cli mcp` is built on the other Crafting Apps' parts. Its tools and results are as before

### Libraries

- FilmCraft, PhotoCraft, EffectCraft, SoundCraft and craft-libs are at newer versions

### Documents

- The manual's pictures were taken again with the new typefaces and screens, including the pick whip, the link list and ▶ menu, PSD button sets and the update check in Preferences

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- DivX / Xvid (MPEG-4 Part 2) video cannot be read yet
- In menus that have not been measured, automatic routing can still go elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`). For the same reason, an update from inside the app goes as far as the download on Windows (the app does not replace itself)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved, resized or rotated in DiscCraft is still as it was in the PSD when the menu is opened in PhotoCraft

## 0.1.0-alpha.17 (2026-11-26)

### Menus

- Video thumbnail buttons in a menu made from a PSD are fixed. The button sets' artwork (the `(%)` video frame and the text) was drawn into one picture of the page, so moving or resizing a button left its frame and text behind, away from the video. As in Encore, a button set's artwork now moves and scales with its button (in motion and pop-up menus too)
- A PSD edited in PhotoCraft and taken back in kept the offsets the frame and the text had been given in DiscCraft before, so they were shifted again from their new place: fixed, they follow the PSD's layers

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)
- The menus in macOS's own menu bar have not been tried on a Mac yet
- A PSD button moved or resized in DiscCraft is still at its old place in the PSD when the menu is opened in PhotoCraft, and a PSD button's artwork does not turn when the button is rotated

## 0.1.0-alpha.16 (2026-11-26)

### Interface

- The Japanese interface now reads as the other ArtCraft Crafting Apps do: the words they share come from the Crafting Apps' shared translations (craft-i18n), and DiscCraft's own were translated again from the plain meaning of the English (エンドアクション → 終了時の動作, 再生リスト → プレイリスト, 初期設定ボタン → 既定のボタン, アクティベート時 → 決定時, ヒストリー → 履歴, "名前 :" → "名前:" and so on). The manual's names of the screen and its pictures follow
- The menu bar is the one the other Crafting Apps use (craft-menu). The menus and their items are as before. Alt or F10 opens them from the keyboard, and the Japanese menus get access keys in the form "ファイル(F)". On Windows About is last in Help and Preferences last in Edit. The display language is chosen in **Edit ▸ Preferences… ▸ Interface** (Window ▸ Language is gone; on macOS it is in the app menu). On macOS the menus are in the system's menu bar
- **Edit ▸ Undo / Redo** and **History** name the step in the English interface too ("Undo Add Button")
- **Help ▸ DiscCraft Help…** opens the chapter manual on GitHub. Resting the pointer on a Help item no longer shows the address it opens

### Command line

- The commands' names and groups, the parameter notes for agents, `disccraft-cli inspect` and the build's result are in English

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)
- The menus in macOS's own menu bar have not been tried on a Mac yet

## 0.1.0-alpha.15 (2026-11-26)

### Documents

- A user manual in chapters with pictures of the screen, in English and Japanese: `docs/manual/`, with a tutorial that makes a DVD with a menu from start to finish, a chapter on disc labels and a glossary with an index. Each chapter opens with what it lets you do, and the finer points sit in boxes of their own. The pictures are taken by DiscCraft itself, so they can be taken again for another language or a changed screen. The release also carries the manual as a PDF, one in English and one in Japanese (`disccraft-<version>-manual-en.pdf` / `-ja.pdf`)

### DVD

- The layer break of the last DVD-9 image built from a project is kept in the project and saved with it: the Build panel's Layer Break group shows it after the project is opened again, and writing that image to a dual-layer disc takes it even without the note beside the image

### Project Preview

- The Project Preview opens a disc whose menu buttons overlap, as Encore's does (the build still refuses it); before, it did not open and the status bar showed the check's errors as a raw dump
- The Project Preview looks more like Encore's: it starts at 100 % (the picture at its own size in the middle, not stretched to the window), the magnification sits under a screen icon, the box of what is playing shows three rows with icons (the menu or title, the button or chapter, still / motion or the time), Title and Menu are picture buttons, and the remote's arrows and Enter are one round pad

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## 0.1.0-alpha.14 (2026-11-25)

### Importing from Blu-ray

- In a Blu-ray project, the disc's subtitles (PG) come in too, as subtitle tracks in the disc's languages. They are taken out of the disc after the timeline is made, while you go on working (the status bar shows how far). Where a playlist cuts a clip while a subtitle shows, the subtitle is carried to the cut's start and cleared at its end. A DVD project does not take them yet

### DVD

- The disc usage of a timeline of several clips counted its clips' own bit rates as the rate that fits the disc, its converted Dolby Digital sound eight times over, and that for its first clip only: fixed (a 3-hour timeline of 7 clips was estimated at 8,198 MB for its rates, now 7,670 MiB)
- In a timeline of several clips (a Blu-ray's playlist imported, for one), a chapter point or a manual layer break in the second or a later clip starts exactly at its frame, as one in the first clip does (before, it moved to the nearest picture group, up to 7 frames away)
- The clips of a timeline of several clips were converted with a maximum video bit rate that left no room for the sound (it stayed at 9.8 Mbps): through a long busy passage, the video and the sound did not fit the DVD's mux rate, and the build stopped with "mux rate exceeded" while multiplexing, after the whole conversion. The maximum is now 9.8 Mbps less the sound's rate (192 kbps for Dolby Digital), as for a timeline of one video, so such timelines are converted again at the next build

### Writing to discs (Windows)

- The Build panel's **Source** can be a **Disc image** made before, as in Encore, when the output is the disc: **Build** writes that image as it is, without building the project again, and the image stays. A DVD-9 image is written with the layer break noted beside it; one larger than a layer without that note is not written to a dual-layer disc
- A DVD+R DL (dual layer) is written by DiscCraft's own commands to the drive. On the first real disc, Windows' writing set the disc's first layer to half the image on its own, not at the layer break DiscCraft had given, and gave up when the drive was slow to answer (at 16 %, leaving a disc that cannot be used). Now the first layer stays at the layer break, the writing waits for a busy drive and goes on from where the drive says, and each step is recorded in `<name>.burnlog.txt` beside the image
- Command line: `disccraft-cli disc-info` prints what the drive tells of the disc in a recorder (a DVD+R's media ID, whether it is empty, open or finalized, its tracks and where the next write goes, a dual-layer disc's first layer), for finding out what a writing that failed left behind
- A DVD+R DL a writing stopped on calls itself blank, but its first layer stays fixed: DiscCraft tells it apart and does not write it (part of it may be written), and the Build panel's disc line says so. `<name>.burnlog.txt` also records the drive's name, the disc's media ID, what the drive says while it is busy, and what it says of a write that failed
- A DVD+R DL written at a speed chosen was verified at that speed at most (the speed asked of the drive holds for reading too), and on the inner part of each layer at about half of it: a DVD-9 written at 2.4x read back at about 1x, so that its verify would have taken longer than the writing. The drive is given its own speeds back once the disc is closed (another program read the same disc at 4 to 7x)

### Disc labels

- **File ▸ Create Disc Label…** (DiscCraft's own) makes the label for a printable disc as a DesignCraft document, to print on the printer's disc tray: the disc's face 120 mm square, the printable ring (from 22 or 43 to 118 mm, as the disc's package says) as a path with a hole that a menu's background fills, so nothing is printed on the hole or past the edge, the disc's name and its named chapters as type, and guides that do not print (on a locked layer, so a logo or a track list pasted in later goes on the face and prints). Without DesignCraft, a PSD for PhotoCraft. Command line: `disccraft-cli disc-label`
- The disc label is linked to the project and kept when the project is saved, with its path relative to the project, so a project moved or copied together with it still finds it. **File ▸ Open Disc Label** opens it again in DesignCraft. The **Create Disc Label** dialog shows the project's label and opens it, links another file (or a label made beside the project before labels were linked), or unlinks it. Command line: `disccraft-cli disc-label … --link`

### Screen

- The disc usage counts what multiplexing adds to the video and sound (about 2 %; it was left out, so the bar showed more room than there was), shown orange in the bar and as its own part of the line under it, as the DVD-ROM content is green. A DVD9 with a manual layer break shows each layer (layer 0 up to the break, at most 4,076 MiB; layer 1 no more than layer 0) and the room left on each, and the project check warns when a layer would be too full
- While a build or a disc writing runs, the **Build Progress** dialog sits in the middle of the window, as in Encore, and the rest of the window cannot be used until it ends (the Build panel's settings, the menus and the keys could be used before, the recorder's **Refresh** among them, which asks the drive while it writes). It shows a bar for each thing the build is doing (the clips are transcoded side by side), and so does the Progress panel; they showed only the last one heard from. **Cancel** stops a build (what is transcoded stays for the next build). A writing shows its step, the time left at its pace, and **Stop** (stopped while the disc is verified, it says that the disc is written and closed but not verified; it said "Writing stopped")
- The window can be minimized while a build or a writing runs: on Windows its taskbar button shows how far it is (a moving bar while a build runs, the share written or verified while a disc is written, red when it failed), and lights up when it ends while the window is not in front
- A build that fails says why in a dialog (**Copy** puts the error on the clipboard). The Build panel used to go back to its settings without a word, the error only in the status bar and under Result at the panel's foot
- Sizes are shown in MiB and GiB, named as they are counted (1 MiB = 1,048,576 bytes): the usage bar, the disc's free space, the build's result and the Properties said "GB" or "MB" for them. A custom disc size is entered in GiB. The command line's build result and project summary say MiB and GiB too
- The buttons of the dialogs are drawn as in the other Craft apps' dialogs: round ends, the default answer (OK, Yes, Create, Close…) filled blue, the others an outline. The Welcome screen's buttons too
- Preferences is laid out as in the other Craft apps: a title bar, the categories in a framed list whose chosen row is shaded across, the labels in a column so that every field starts at the same place, the notes under the fields in small dim type, and the Media and Menus settings in titled groups

### Conversion speed

- Several clips converted side by side for a DVD no longer hold each other up: each picture's work (scaling, color conversion, the encoder's slices) runs on one shared set of threads instead of new threads for every picture, and the programs reuse the memory of the pictures. Five clips at once convert 1.8 times as fast (they used about half the processor), one clip alone 1.3 times
- The clips of a timeline of several clips (a Blu-ray's playlist imported, for one) are converted for a DVD side by side, each on a processor core of its own, before they are joined; they were converted one after another on one core (a playlist of 7 clips took as long as all of them in a row)
- Two-pass conversion also runs on the GPU (the hardware encoder): one pass, then, only when the size came out more than 2 % off the target, once more with the average corrected, so the size lands within about 1 % of the target. Four to six times as fast as two passes on the processor, at a picture as good or better
- A 4K or 720p source made into a Blu-ray's 1080p is scaled as it is too, without the round trip through RGB (4K to 1080p about twice as fast)
- In a Blu-ray's HD conversion, a source already at the disc's size and colors (1080p BT.709, a Blu-ray's own video for example) goes to the encoder as decoded. Encoding on the GPU is nearly twice as fast (114 to 218 frames a second), and on the processor about a fifth faster. The round trip of the colors through RGB is gone, so the picture also stays as it was

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound are not imported; the disc's subtitles come into a Blu-ray project only, not yet into a DVD project
- Writing to discs is Windows only. DVD-R and DVD+R DL (dual layer) have been written in a real drive; DVD+R, DVD-RW, DVD+RW, BD-R and BD-RE not yet
- A disc label is printed from DesignCraft. DiscCraft does not yet place it where a printer's disc tray prints it: with a printer that prints the tray from an A4 page, place the label on that page in DesignCraft
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## 0.1.0-alpha.13 (2026-11-24)

### Importing from Blu-ray (BD to DVD)

- **File ▸ Import ▸ Blu-ray…**: choose a playlist from a disc drive, a disc folder (one with `BDMV` in it) or a mounted disc image, and a timeline is made from it: the clips cut to the stretches that play, the chapter points, and an audio track for each sound stream (LPCM and AC-3, in the disc's languages). For turning a Blu-ray into a DVD
- The Blu-ray's menus come in too, as drafts of DVD menus (a BD and a DVD differ in how many buttons they have and where, so tidy them up after the import)
- Command line: `disccraft-cli bd-chapters <D: | disc folder | .mpls>` (the playlists and the chapters of the main one; also as `--json` or `--ogm`)

### Media that can be read

- Subtitles inside an MKV (text and PGS) come in as subtitle tracks
- A sound stream's language (an MKV's language tag, a TS / M2TS's language) becomes the audio track's language. The Blu-ray language codes cover every language
- A track that uses the second or a later sound stream shows its number in the clip's name

### Writing to discs (Windows)

- DVD+R DL (dual layer) is written with the layer change where the image's layer break is (not yet tried on a real dual-layer disc)

### Monitor and playback

- **Fast playback** (0.5× to 8×): J slower, L faster, K stop. Up to 2× the sound keeps its pitch (handy for finding where to put chapter points)
- The Monitor's controls are one bar, as in Encore. The current time can be dragged sideways a frame at a time, or clicked and typed. Home / End go to the start and the end
- Playback in the Monitor stuttered right after a project was opened, while the timeline's clip pictures were being made: fixed
- The video output's full screen is no longer covered by the taskbar

### Timeline and chapters

- Adding or moving a chapter made the button links and playlists that pointed at chapters move to another chapter: fixed
- Several chapters can be added to a chapter playlist at once
- The timeline looks like Encore's: the picture at each clip's head and chapter, file names with their extension, numbered chapter flags, finer ruler ticks, a playhead with a yellow head and a red line, and ◂ ▸ and eye in the track headers
- A new timeline's chapter 1 gets a poster frame, as in Encore (where something first shows when the start is black)
- A frame given in seconds sometimes showed the frame before it: fixed

### Menus

- A 16:9 DVD menu also carries the highlights for letterboxed viewing
- The Menu Viewer's bar is picture buttons in Encore's order. Normal / Selected / Activated go one at a time, as in Encore, and lay that state's subpicture over every button
- A menu with a video background sometimes stayed black in the Menu Viewer and in thumbnails: fixed
- The Library's kind toggles and actions are picture buttons as in Encore (a click shows that kind only, Ctrl+click adds or removes it)

### Flowchart

- Laid out and drawn as Encore's (link lines, tray, zoom, scroll bars, dragging, context menus). Readable with many links
- The pick whip links to chapter markers and menu buttons

### Screen

- All text in Encore's typefaces (Tahoma for Latin letters and digits, MS UI Gothic for Japanese; the Windows fonts are used)
- Fields, lists, group frames, panel menus (the ≡ at the right end of the tab strip) and the Build panel look like Encore's
- **Light appearance**: Preferences ▸ Interface ▸ Brightness switches between dark and light
- Errors, warnings and passes are told apart by a shaped mark as well as by color, so that every kind of color vision can tell them apart
- Progress is added to the upper right tabs
- Default names such as those of exports follow the display language

### Libraries

- FilmCraft, craft-libs, PhotoCraft, EffectCraft and SoundCraft updated to their latest versions

### Known limitations

- Importing from Blu-ray reads only discs without encryption. DTS and Dolby TrueHD sound and subtitles are not imported
- Writing to discs is Windows only. Only DVD-R has been tried in a real drive; DVD+R (dual layer included), DVD-RW, DVD+RW, BD-R and BD-RE not yet
- DV time code (subcode) is not read (Encore does not read it either). DVCPRO HD and DV inside MXF cannot be read
- Automatic routing still sometimes goes elsewhere than Encore's
- Not signed with a developer certificate. On Windows SmartScreen asks the first time the installer runs, on macOS Gatekeeper the first time (right-click ▸ Open, or remove it with `xattr -d com.apple.quarantine`)

## Earlier versions

The changes up to 0.1.0-alpha.12 are in the notes of each GitHub release ([v0.1.0-alpha.12](https://github.com/mOqOm/DiscCraft/releases/tag/v0.1.0-alpha.12) and the others).
