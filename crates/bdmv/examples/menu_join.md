# Testing a motion menu across PlayItem boundaries

This developer example isolates playlist and interactive graphics (IG) behaviour
from encoding. It writes five files to a **new** overlay directory. Use a short
local DiscCraft test menu with one persistent button composition. The example
loads the clip into memory and removes every packet of its IG PID from the
continuation. Animated or changing IG and menus with an intro are unsuitable.

## Prepare the input first

Use a sequential single-item motion menu with a closed, independently decodable
AVC loop, inline IG and stereo LPCM at 48 kHz. Verify the video and sound span
the same window, including the last frame and audio unit. Check transport timing
and decoder buffer occupancy across the join separately. The example checks the
playlist shape, 5 ms grid and packet arrival span. It cannot verify media content,
decoder state or sound continuity. Ordinary exports may fail these preconditions.

The physical trial used a specially prepared clip on top of 43a25dc. Five
192-frame cycles at 24000/1001 gave 960 frames in 40.040 s, exactly 1,801,800
playlist ticks. Music was synthesized for 1,921,920 samples per channel (8,008
units of 240 samples). The original 8.000 s soundtrack would be short for
8.008 s of picture. The local encoder used the fractional duration and the
mux experiment limited preroll to 251 ms before the first LPCM PTS. The measured
arrival span went from 40.37166 s to 40.03696 s, leaving 3.04 ms. These fixture
adjustments are outside this example. Do not infer buffer compliance from that gap.

## Run the experiment

Substitute the source folder containing BDMV, playlist number, unused clip
number, play count and a fresh output directory.

```sh
cargo run -p disccraft-bdmv --example menu_join -- source 00013 00035 90 overlay
```

Copy the entire source to a disposable folder. Merge the overlay into that
copy, replacing the main and backup playlists. Run DiscCraft check-disc on
the folder and again on the ISO made with build-from.

The original item retains connection condition 1. The next 89 use condition 5
and share one extra clip. Repeating the original clip directly triggered an
unconsumed IG composition diagnostic in libbluray. The extra clip replaces IG
with null packets at the same addresses (92 packets in the trial). It retains
arrival timestamps, PAT, PMT and CLPI, including the IG declaration. This
costs a second copy of the media. Whether retaining those declarations without
a second IG payload is portable remains open.

## Check playback

1. Confirm that the buttons appear and that picture and music advance.
2. Select a non-default button just before the first join. Check that selection
   survives, music and motion continue and the remote still moves the highlight.
3. Activate the selected button across the next join. Check the title and return.
4. Test the final playlist restart separately. With 90 items it occurs after
   3,603.6 s. The movie object still replays the playlist and may pause there.

On the test BD-RE the Panasonic UB820 operator reported smooth looping.
The trial duration was not recorded. Accelerated libbluray navigation covered
89 joins, selection, title launch, return and playlist replay. It cannot measure
player latency. The trial changed timing, music and playlist structure together,
so it does not isolate a single cause.
