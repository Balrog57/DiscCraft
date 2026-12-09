English | [日本語](audio-quality.ja.md)

# Sound quality (AC-3 and LPCM, the source as 100 %)

How the sound DiscCraft makes from audio that does not fit a disc (FLAC, AAC, MP3, Ogg and so on) compares with the
source: AC-3 (Dolby Digital) as usual, and LPCM when PCM is chosen on a DVD. As in [picture quality](https://github.com/mOqOm/DiscCraft/blob/main/docs/picture-quality.md),
the source is 100 % and the loss is written as a minus figure. The nearer 0 %, the nearer the source. Sound that goes
onto a disc as it is (48 kHz WAV, AC-3 and so on) is not converted, so it loses nothing.

- Measure: a score of how much the sound is heard as the source (Google's ViSQOL v3, audio mode). The score is a
  MOS-LQO (1 to 5, higher is better); the source against itself scores 4.73. With 4.73 as 100 % and 1 as 0 %, the
  loss = (4.73 − score) ÷ (4.73 − 1) × 100.
- Conversion: DiscCraft's usual settings (192 kbit/s for stereo, 48 kHz). The source's sound is given as FLAC, a DVD
  is built, and the AC-3 is taken from its VOB.
- Compared with: ffmpeg's AC-3 encoder (`ac3`) at 192 kbit/s (the same as DiscCraft) and 448 kbit/s (the most a DVD's
  AC-3 can have).
- Every AC-3 is decoded by the same decoder (ffmpeg) and lined up in time before the comparison.
- Sources: the six below (11 seconds each, 48 kHz, 16-bit, stereo).
- Measured on 9 December 2026. "Before" is before the work on the AC-3 encoder (the version of 8 December 2026), "now"
  is after it.

A guide (the score's 1 to 5 are the same five steps as the scores people give when they listen):

| Score (MOS-LQO) | Loss | Heard as |
|---|---|---|
| 4.73 | 0 % | the same as the source |
| 4 | −20 % | good |
| 3 | −46 % | fair |
| 2 | −73 % | poor |

## Sound formats on the discs and what DiscCraft does with each

| Disc | Sound format | Makes it (converts to it) | Puts it in as it is | Cannot |
|---|---|---|---|---|
| DVD | LPCM | sound set to PCM in its transcode settings (48 kHz, 16-bit, stereo or 5.1); WAV clips that are moved, trimmed or joined; menu sound | WAV at 48 or 96 kHz, 16, 20 or 24-bit | — |
| DVD | Dolby Digital (AC-3) | the usual form of converted sound (192 kbit/s for stereo, 448 kbit/s for 5.1) | AC-3 files, and the AC-3 of MPEG program and transport streams | — |
| DVD | MPEG-1 Layer II (PAL DVD only) | — | on a PAL DVD, `.mp2` and `.mpa` at 48 kHz | cannot make it (on an NTSC DVD it is converted to Dolby Digital) |
| DVD | DTS | — | `.dts` (48 kHz, up to 1509.75 kbit/s) | cannot make it |
| Blu-ray | LPCM | WAV clips that are moved, trimmed or joined; menu sound (48 kHz, 16-bit) | WAV at 48, 96 or 192 kHz, 16, 20 or 24-bit (up to 8 channels and 27.648 Mbit/s) | other converted sound cannot be made PCM (it becomes Dolby Digital) |
| Blu-ray | Dolby Digital (AC-3) | the usual form of converted sound (as on a DVD) | as on a DVD; also the Dolby Digital carried in the Dolby TrueHD of an imported Blu-ray | — |
| Blu-ray | DTS | — | `.dts` (48 kHz, up to 1509.75 kbit/s); the core of the DTS and DTS-HD of an imported Blu-ray | cannot make it |
| Blu-ray | Dolby TrueHD | — | — | cannot make it or put it in as it is (from an imported Blu-ray, the Dolby Digital in it goes in) |
| Blu-ray | DTS-HD Master Audio | — | — | cannot make it or put it in as it is (from an imported Blu-ray, its DTS core goes in) |
| Blu-ray | Dolby Digital Plus (E-AC-3) | — | — | cannot make it or put it in as it is (it is converted to Dolby Digital) |

What goes in as it is does not change, so only the sound DiscCraft converts is compared on this page.

## AC-3 (stereo, 192 kbit/s)

| Source | Before | Now | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| Orchestra | −33.6 % | **−1.6 %** | −2.0 % | −0.9 % |
| String quartet | −51.3 % | **−0.2 %** | −0.2 % | 0 % |
| Harpsichord | −5.6 % | **−0.7 %** | −4.1 % | −1.0 % |
| Guitar | −19.2 % | **−0.4 %** | −1.7 % | 0 % |
| Music with drums | −41.2 % | **−0.2 %** | −0.2 % | 0 % |
| Speech | −25.8 % | **−0.7 %** | −2.8 % | −2.5 % |
| **Mean** | −29.4 % | **−0.6 %** | −1.8 % | −0.7 % |

Scores (MOS-LQO):

| Source | Before | Now | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| Orchestra | 3.48 | **4.67** | 4.66 | 4.70 |
| String quartet | 2.82 | **4.72** | 4.72 | 4.73 |
| Harpsichord | 4.52 | **4.71** | 4.58 | 4.70 |
| Guitar | 4.01 | **4.72** | 4.67 | 4.73 |
| Music with drums | 3.20 | **4.72** | 4.73 | 4.73 |
| Speech | 3.77 | **4.71** | 4.63 | 4.64 |
| **Mean** | 3.63 | **4.71** | 4.66 | 4.71 |

## Sound not at 48 kHz (a CD's 44.1 kHz and so on)

A disc's sound is 48 kHz, so sound at a CD's 44.1 kHz or DV's 32 kHz is made 48 kHz before it is made AC-3. The six
sources above were made 44.1 kHz 16-bit (by ffmpeg's soxr at its highest precision) and given to DiscCraft, and the
48 kHz sound DiscCraft made of them (before AC-3) was compared with the 48 kHz original. The yardstick is the same
44.1 kHz sound made 48 kHz by ffmpeg's soxr at its highest precision.

| Source | Before | Now | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | −4.3 % | **−0.3 %** | −0.3 % |
| String quartet | −5.4 % | **0 %** | 0 % |
| Harpsichord | −1.6 % | **−0.3 %** | −0.3 % |
| Guitar | −6.0 % | **0 %** | 0 % |
| Music with drums | −15.8 % | **0 %** | 0 % |
| Speech | −7.9 % | **−1.4 %** | −1.6 % |
| **Mean** | −6.8 % | **−0.3 %** | −0.4 % |

"Before" is linear interpolation between two samples (DiscCraft's old conversion) worked out at the same positions (for
the orchestra it gives the same SNR as the old version's real output). Linear interpolation lost treble (for 44.1 kHz
sound, 1.4 dB off 8 to 12 kHz and 4.9 dB off 18 to 20 kHz) and added folded-back sound. Now it is band-limited
interpolation (a Kaiser-windowed sinc), flat to 20 kHz.

## LPCM (when PCM is chosen)

On a DVD, sound that is converted goes on as 48 kHz 16-bit LPCM instead of Dolby Digital when its **Transcode Settings**
say **PCM** (1.536 Mbit/s for stereo). The sources' sound was given as FLAC, a DVD was built with every sound set to
PCM, and the LPCM taken from its VOB (by ffmpeg) was compared with the source. The yardsticks are the same FLAC made
48 kHz 16-bit by ffmpeg (swr with its usual settings, and soxr at its highest precision). Every sound is given to
ViSQOL at 48 kHz.

### 44.1 kHz 16-bit sound

As in the section above, the six sources were made 44.1 kHz 16-bit (by ffmpeg's soxr at its highest precision) and
given to DiscCraft, and the result was compared with the 48 kHz original.

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **−0.3 %** | −0.4 % | −0.3 % |
| String quartet | **0 %** | 0 % | 0 % |
| Harpsichord | **−0.3 %** | −0.4 % | −0.3 % |
| Guitar | **0 %** | 0 % | 0 % |
| Music with drums | **0 %** | 0 % | 0 % |
| Speech | **−1.4 %** | −1.8 % | −1.6 % |
| **Mean** | **−0.3 %** | −0.4 % | −0.4 % |

Scores (MOS-LQO):

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **4.72** | 4.72 | 4.72 |
| String quartet | **4.73** | 4.73 | 4.73 |
| Harpsichord | **4.72** | 4.72 | 4.72 |
| Guitar | **4.73** | 4.73 | 4.73 |
| Music with drums | **4.73** | 4.73 | 4.73 |
| Speech | **4.68** | 4.67 | 4.67 |
| **Mean** | **4.72** | 4.72 | 4.72 |

### 48 kHz 24-bit sound

The 24-bit sound was given as FLAC (a 24-bit WAV is not converted: it goes on as 24-bit LPCM as it is). The orchestra,
the string quartet and the music with drums were recorded at 48 kHz 24-bit, and the same parts as the sources above
were cut from the recordings. The harpsichord (recorded at 96 kHz 16-bit) and the guitar (44.1 kHz 16-bit) were made
48 kHz 24-bit from their recordings by ffmpeg's soxr at its highest precision. The speech was recorded at 16 bits, so
its 24 bits have the low 8 bits zero. Each was compared with the 24-bit sound itself. In brackets: how small the error
of making it 16-bit is (SNR; the higher, the nearer the source).

| Source | DiscCraft | ffmpeg (swr, usual settings) | ffmpeg (soxr, highest precision) |
|---|---|---|---|
| Orchestra | **0 %** (86.0 dB) | 0 % (80.0 dB) | 0 % (80.0 dB) |
| String quartet | **0 %** (71.9 dB) | 0 % (66.0 dB) | 0 % (66.0 dB) |
| Harpsichord | **0 %** (82.0 dB) | 0 % (76.0 dB) | 0 % (76.0 dB) |
| Guitar | **0 %** (81.2 dB) | 0 % (75.2 dB) | 0 % (75.2 dB) |
| Music with drums | **0 %** (79.1 dB) | 0 % (73.1 dB) | 0 % (73.1 dB) |
| Speech | **0 %** (the same as the source) | 0 % (the same as the source) | 0 % (the same as the source) |
| **Mean** | **0 %** | 0 % | 0 % |

The scores (MOS-LQO) are all 4.73.

- 48 kHz 16-bit sound (FLAC and so on) made LPCM does not differ from the source in a single sample (every sample of
  the six sources was compared).
- The LPCM of 44.1 kHz sound is the same, sample for sample, as the 48 kHz sound DiscCraft made of it in the section
  above.
- 24-bit sound is rounded to the nearest 16-bit value, without dither (every sample was the rounded value). ffmpeg's
  usual settings drop the low 8 bits (every sample was the truncated value), so its error is 6 dB larger. soxr does
  nothing at 48 kHz to 48 kHz: its output was the same as the usual settings'.
- ViSQOL could not tell any of the 16-bit errors apart from the source (ffmpeg with triangular dither added also
  scored 0 %).

## Sources

| Source | What it is | Origin and licence |
|---|---|---|
| Orchestra | Grieg, "In the Hall of the Mountain King" from Peer Gynt Suite No. 1 (the full orchestra with cymbals) | played by the Musopen Symphony, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Grieg_-_Peer_Gynt_Suite_No._1,_Op._46_-_IV._In_the_Hall_of_the_Mountain_King_%28Musopen_Symphony%29.flac)) |
| String quartet | Haydn, String Quartet "The Lark", first movement (quiet; most of it is soft) | played by the Musopen String Quartet, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Haydn_-_String_Quartet,_Op._64_No._5_in_D_major_%27The_Lark%27_-_I._Allegro_moderato_%28Musopen_String_Quartet%29.flac)) |
| Harpsichord | Daquin, "Le Coucou" | played by Richard D Siegel, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Louis-Claude_Daquin_Le_Coucou.flac)) |
| Guitar | Albéniz, "Asturias (Leyenda)" | played by Michael Laucke, public domain ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Legend_%28Leyenda%29_performed_by_Michael_Laucke.flac)) |
| Music with drums | "Speakeasy" | by Peeeeet, [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Speakeasy.flac)) |
| Speech | English read by a man and a woman (recorded without noise) | the clean test set of C. Valentini-Botinhao, Noisy speech database for training speech enhancement algorithms and TTS models (University of Edinburgh, 2017), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) ([DOI 10.7488/ds/2117](https://doi.org/10.7488/ds/2117)) |

Only the scores are given here; the sound itself is not handed out.

## What changed

- The AC-3 encoder (craft-libs' craft-audio; DiscCraft uses a version with this work in it):
  - Short transforms (short blocks) only where a sound starts. Everywhere else the long transform codes down to the
    bass in finer steps
  - Where the left and right of stereo are alike, they are coded as their sum and difference (rematrixing)
  - A frequency band left with no bits comes back as noise of about the right level, not silence (dither)
  - At higher bit rates the coded band is wider (from 19.8 kHz to 21.75 kHz at 192 kbit/s stereo, up to AC-3's top,
    23.7 kHz, at 448 kbit/s)
  - Short blocks code the whole band too
  - Mono at 96 kbit/s and stereo at 448 kbit/s improved the same way. AC-3 encoding takes 10 to 20 % longer (0.5 s
    becomes 0.6 s for 11 seconds of sound)
- Sound not at 48 kHz: band-limited interpolation instead of linear interpolation between two samples (the section
  above)
