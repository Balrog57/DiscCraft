"""Generate a small, synthetic DC_CONTINU input in a new directory."""
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import wave


def generate(root):
    root.mkdir()
    video = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
             "color=c=0x163252:s=1920x1080:r=24000/1001",
             "-c:v", "libx264", "-threads", "4", "-preset", "veryfast",
             "-pix_fmt", "yuv420p", "-g", "24", "-level:v", "4.1",
             "-x264-params", "bluray-compat=1:aud=1:open-gop=0"]
    subprocess.run(video + ["-frames:v", "96", "-mpegts_m2ts_mode", "1",
                            "title.m2ts"], cwd=root, check=True)
    subprocess.run(video + ["-vf", "drawbox=x=0:y=350:w=1920:h=70:color=cyan:t=fill,"
                            "hue=h=360*t/8.008", "-frames:v", "960", "menu.mp4"],
                   cwd=root, check=True)
    with wave.open(str(root / "loop.wav"), "wb") as track:
        track.setparams((2, 2, 48000, 0, "NONE", "PCM"))
        period = b"".join(struct.pack("<hh", *(
            round(2200 * math.sin(math.tau * tone * n / 48000))
            for tone in (250, 375))) for n in range(384384))
        track.writeframes(period * 5)

    def asset(key, kind, name):
        return dict(id=key, kind=kind, name=name, offline=False,
                    path=str(root / name), relativePath=name)

    home = dict(menu=19)
    settings = dict(kind="bluRay", name="DC_CONTINU", bdVideo="1080p23.976",
                    capacity="bd25", standard="ntsc", widescreen=True,
                    bdSourceVideoOnly=True, firstPlay=home, titleRemote=home)
    title = dict(id=4, video=104, name="Test", endAction=home, menuRemote=home,
                 widescreen=True, audio=[], subtitles=[], chapters=[dict(time=0, name="Start")])
    button = dict(name="Play", label="Play", link=dict(timeline=4),
                  rect=dict(x=160, y=620, w=420, h=100), routes=[0]*4,
                  autoActivate=False, syncName=False, textSubpicture=True)
    menu = dict(id=19, name="Loop", audio=161, durationSeconds=8,
                background=dict(kind="video", asset=160, seconds=8),
                buttons=[button], autoRoute=True, defaultButton=0, endAction="notSet",
                highlightColor=[255,190,75], textColor=[255]*3, texts=[], guides=[])
    project = dict(settings=settings, nextId=162, menus={19: menu}, timelines={4: title},
                   playlists={}, slideshows={}, assets={
                       104: asset(104, "video", "title.m2ts"),
                       160: asset(160, "video", "menu.mp4"),
                       161: asset(161, "audio", "loop.wav")})
    doc = dict(format="disccraft-project", version=1, project=project)
    (root / "loop.dcproj").write_text(json.dumps(doc, indent=2), encoding="utf-8")


if __name__ == "__main__":
    generate(Path(sys.argv[1]).resolve())
