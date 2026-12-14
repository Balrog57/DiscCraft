"""Measure the synthetic clip. This is not a buffer model."""
import json
from pathlib import Path
import struct
import subprocess
import sys
import wave


def check(clip, wav):
    packets = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_packets", "-show_entries",
        "packet=stream_index,pts", "-of", "json", clip]))["packets"]
    for index, count, low, high in [(0, 960, 3753, 3754), (1, 8008, 450, 450)]:
        pts = sorted(p["pts"] for p in packets if p["stream_index"] == index)
        if len(pts) != count:
            raise ValueError(f"stream {index}: {len(pts)} packets, expected {count}")
        if index == 0:
            start = pts[0]
        if pts[0] != start or any(not low <= b - a <= high for a, b in
                                  zip(pts, pts[1:] + [start + 3603600])):
            raise ValueError(f"stream {index}: discontinuous PTS")
    pcm = subprocess.check_output(["ffmpeg", "-v", "error", "-xerror", "-i", clip,
                                   "-map", "0:a:0", "-f", "s16le", "-"])
    with wave.open(str(wav), "rb") as track:
        if len(pcm) != 1921920 * 4 or pcm != track.readframes(track.getnframes()):
            raise ValueError("PCM differs from input")
    data = clip.read_bytes()
    stamps = [v & 0x3fffffff for v, in struct.iter_unpack(">I188x", data)]
    span = sum((b - a) & 0x3fffffff for a, b in zip(stamps, stamps[1:]))
    margin = 3603600 * 300 - span
    print(f"960 pictures, 1921920 samples/channel, arrival margin {margin / 27000:.6f} ms")
    if margin <= 0:
        raise ValueError("arrival span reaches the next play")


if __name__ == "__main__":
    check(Path(sys.argv[1]), Path(sys.argv[2]))
