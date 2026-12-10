from pathlib import Path
import hashlib, json, os, subprocess as sp, sys
p=Path(__file__).parent
def run(name,*cmd,require=True,binary=False):
    r=sp.run(list(map(str,cmd)),capture_output=True,timeout=240)
    if not binary:
        (p/f'{name}.log').write_bytes(r.stdout+b'\n'+r.stderr)
    if require and r.returncode:
        raise RuntimeError(f'{name}: {r.stderr[-1200:]!r}')
    return r
def c(cli,proj,cmd,**a):
    return json.loads(run(f'{proj.stem}-{cmd}',cli,'exec',proj,cmd,json.dumps(a)).stdout)
def make():
    video=p/'source-avc.m2ts'
    flac=p/'source-7.1-96k-24.flac'
    nonmatching=p/'source-44k.flac'
    if not video.is_file():
        run('generate-avc','ffmpeg','-v','error','-f','lavfi','-i','testsrc2=s=1920x1080:r=24:d=2','-pix_fmt','yuv420p','-c:v','libx264','-preset','fast','-threads','4','-x264-params','bluray-compat=1:aud=1:open-gop=0','-level:v','4.1','-mpegts_m2ts_mode','1',video)
    if not flac.is_file():
        freqs='|'.join(f'0.5*sin(2*PI*{hz}*t)' for hz in [220,330,440,55,550,660,770,880])
        run('generate-flac','ffmpeg','-v','error','-f','lavfi','-i',f'aevalsrc={freqs}:c=7.1:s=96000:d=1','-c:a','flac','-sample_fmt','s32',flac)
    if not nonmatching.is_file():
        run('generate-flac44','ffmpeg','-v','error','-f','lavfi','-i','sine=r=44100:d=1','-c:a','flac',nonmatching)
    return video,flac,nonmatching
def codes(label,path):
    r=run(f'{label}-streams','ffprobe','-v','error','-show_entries','stream=codec_name,profile,sample_rate,channels,channel_layout,bits_per_raw_sample,r_frame_rate','-of','json',path)
    return json.loads(r.stdout)['streams']
def video_sha(path):
    r=run('hash-video','ffmpeg','-v','error','-i',path,'-map','0:v:0','-c','copy','-f','h264','-',binary=True)
    return hashlib.sha256(r.stdout).hexdigest()
def pcm(path):
    return run('decode-pcm','ffmpeg','-v','error','-i',path,'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-',binary=True).stdout
def disc(label,cli,video,flac,kind='bluRay'):
    proj=p/f'{label}.dcproj'
    c(cli,proj,'file.new',kind=kind,standard='pal')
    if kind=='bluRay':
        c(cli,proj,'disc.setBlurayVideo',video='1080p24')
        c(cli,proj,'disc.setBluraySourceVideoOnly',on=True)
    tid=c(cli,proj,'timeline.import',paths=[video.as_posix()])['timelines'][0]
    asset=c(cli,proj,'asset.import',path=flac.as_posix())['asset']
    c(cli,proj,'timeline.addAudioTrack',timeline=tid,asset=asset,language='fr')
    folder=p/label
    run(f'{label}-build',cli,'build',proj,'--out',folder)
    pattern='BDMV/STREAM/*.m2ts' if kind=='bluRay' else 'VIDEO_TS/VTS_*_1.VOB'
    stream=max(folder.glob(pattern),key=lambda path:path.stat().st_size)
    print(label,codes(label,stream),flush=True)
    run(f'{label}-struct',cli,'check-disc',folder)
    if kind=='bluRay':
        assert video_sha(video)==video_sha(stream), label
        print(label,'AVC byte-identical',flush=True)
    return stream
v,f,n=make()


candidate=Path(sys.argv[1])
out=disc('candidat',candidate,v,f)
data=pcm(f)
written=pcm(out)
print('PCM source',len(data),'disc',len(written),'SHA-256',hashlib.sha256(data).hexdigest(),flush=True)
assert data==written, (len(data),len(written),hashlib.sha256(written).hexdigest())
alt=disc('candidat-44k',candidate,v,n)
assert any(s.get('codec_name')=='ac3' for s in codes('candidat-44k',alt))
dvd=disc('candidat-dvd',candidate,v,f,kind='dvd')
assert any(s.get('codec_name')=='ac3' and s.get('channels')==6 for s in codes('candidat-dvd',dvd))


