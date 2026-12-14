# UB820 motion menu experiment, revision 1

This fork test branch is based on upstream 37f6688d18f0a390f7edd45d39e334c02f1858c3.
It applies the changes of #141 (5fa54271430c4ef7f68afb7c0d864942f3cf8c7a)
without enabling automatic joins. The separate [trial patch](trial.patch) is
a record of the preparation of the physical test disc. It is intentionally
inactive. Neither #139 nor #45 is part of the branch.

## Reproduce the timing experiment

Use two separate source trees and separate Cargo target directories. Save the
absolute path of this directory as LAB. Use a fresh directory for each run.
The generator needs Python 3 and FFmpeg with libx264. Its colour band and
two tones replace the original artwork and music. No external media are needed.

1. In a clean **historical** source tree at 43a25dcfa8451957c7adff186e502b76ad8c5cb1,
   run the following commands (POSIX shell notation). Keep the unmodified
   build for a negative control if desired.

```sh
git apply --check "$LAB/trial.patch"
git apply "$LAB/trial.patch"
cargo build --locked -p disccraft-cli
python "$LAB/fixture.py" input
target/debug/disccraft-cli build input/loop.dcproj --out prepared --cache trial-cache
python "$LAB/measure.py" prepared/BDMV/STREAM/00002.m2ts input/loop.wav
```

2. Use the **integration** tree for the playlist step. Set PREPARED to the
   absolute path of the prepared folder. Use a new directory for the overlay.

```sh
cargo test --locked -p disccraft-bdmv --all-targets
cargo run --locked -p disccraft-bdmv --example menu_join -- "$PREPARED" 00002 00003 90 overlay
```

3. Copy the prepared directory to a fresh folder and copy the overlay into
   that copy, including BACKUP. Check the result using DiscCraft check-disc.
   See [the navigation procedure](../../../crates/bdmv/examples/menu_join.md).

## Scope

The historical patch uses the exact test project name DC_CONTINU and menu 19.
It forces 40.040 s instead of the nominal eight seconds, checks 960 pictures
and 1,921,920 stereo sample frames and sets the endpoint at 3,603,600 ticks
of 90 kHz. Five periods of 192 frames at 24000/1001 fit exactly into 8,008
LPCM units of 5 ms. The queue floor is the first LPCM PTS minus 6,750,000
and another 27,000 ticks at 27 MHz (251 ms in total). **Do not ship this patch.**
The mux guard uses stream counts alone and could affect unrelated clips.
Upstream #140 changed scheduling and encoder buffer checks. The patch does
not apply to that muxer and should not be transplanted blindly.

An arrival margin above zero does not establish decoder buffer compliance.
The continuation retains IG signalling with null packets. Epoch Continue,
ATC_Delta, other players and the final PlayPL restart remain open questions.
The synthetic single-button menu exercises timing only. Use the multi-button
trial to test selection across joins.

## Windows observations

| Input | Arrival margin | Result |
| --- | ---: | --- |
| Original timed clip before the queue adjustment | -331.660444 ms | Overlay refused |
| Same original test with the queue adjustment | +3.040000 ms | 92 IG packets replaced on continuation |
| Fresh synthetic fixture above | +3.168000 ms | 21 IG packets replaced on continuation |

Both adjusted inputs yielded 960 pictures and 1,921,920 identical samples
per channel against their respective WAVs. The synthetic 90-item folder passed
check-disc with zero warnings and errors. Packet sizes and timing may vary with
the toolchain. The test used Rust 1.100.1 (Windows GNU), FFmpeg 8.1.1 and
a Windows Common Controls v6 manifest on local CLI executable copies.

On the original local input the rebuilt historical experiment reproduced
all 156 prepared files. Both #141 and this branch produced identical five-file
overlays. All 159 final files matched the physical trial's source tree by
SHA-256. Accelerated libbluray navigation crossed 89 joins, retained selection,
launched the selected title, returned to the menu and replayed the playlist.
The [hardware observation](https://github.com/mOqOm/DiscCraft/pull/141#issuecomment-7696889193)
covered at most ten minutes. No hardware observation of the full restart.

## Integration smoke tests

The unmodified upstream BDMV suite passed 38 tests, the isolated #141
revision passed 40 and this integration passed 41. The integration CLI built
a separate ten-title synthetic HDMV ISO. All ten AVC and AC-3 elementary
streams matched the inputs byte for byte at 24000/1001 fps. Each 5.1 FLAC
decoded to 960,957 sample frames followed only by three zero frames in LPCM.
The separate 191,997-frame stereo case also had three trailing zero frames.
Strict mode rejected the 44.1 kHz input and a deliberately inconsistent
FLAC sample count while retaining a sentinel output. The explicitly selected
normal-mode control produced six-channel AC-3 at the output. The normal
export still restarts the motion playlist.

No production encoder changes are enabled in this branch. The results above
are local Windows tests, not a release qualification.
