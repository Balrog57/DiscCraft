# 25. コマンドの一覧

[目次](README.md) ・ 前の章: [24. 用語集](24-glossary.md#24-用語集) ・ 次の章: [26. 画面の項目の一覧](26-screen-reference.md#26-画面の項目の一覧)

> **この章でできること**
>
> - DiscCraft のすべてのコマンドと、そのパラメーターを調べる

DiscCraft のすべての操作はエンジンのコマンドで、画面からも、コマンドライン（`disccraft-cli exec` / `run`、[20 章](20-command-line.md#20-コマンドラインとスクリプト)）と MCP（[21 章](21-mcp.md#21-ai-エージェントから使うmcp)）からも同じことができる。この章は `disccraft-cli commands` が出す一覧と同じもので、DiscCraft のコマンドから作っている。

> **詳しく**
>
> - 各行は、コマンドの ID、名前（取り消しの履歴に出る名前）、パラメーター（JSON。英語のまま）
> - `"名前"?:` の `?` は省いてよいもの、`id` はプロジェクトの項目の番号（コマンドの結果や `project.inspect` で分かる）
> - 「取り消せない」と書いたコマンドは、取り消しの履歴に入らない（ファイルの書き出し、ビルド、プレビューなど）

## 25.1 プロジェクト (`file`)

- `file.new` — 新規プロジェクト（ファイル）。Ctrl+N（Mac は ⌘N）。取り消せない  
  `{"kind"?: "dvd"|"bluRay", "standard"?: "ntsc"|"pal", "discardChanges"?: bool (in the open window: lose its unsaved changes)}`
- `file.open` — プロジェクトを開く（ファイル）。Ctrl+O（Mac は ⌘O）。取り消せない  
  `{"path": string, "discardChanges"?: bool (in the open window: lose its unsaved changes)}`
- `file.save` — 保存（ファイル）。Ctrl+S（Mac は ⌘S）。取り消せない  
  `{"path"?: string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}`
- `file.saveAs` — 名前を付けて保存（ファイル）。Ctrl+Shift+S（Mac は ⇧⌘S）。取り消せない  
  `{"path": string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}`

## 25.2 プロジェクトパネルとチェック (`project`)

- `project.remove` — 項目を削除（プロジェクト）  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow"|"playlist", "id": id}`
- `project.duplicate` — 項目を複製（プロジェクト）  
  `{"kind": "timeline"|"menu"|"slideshow"|"playlist"|"chapterPlaylist", "id": id} → {"kind", "id"} (the copy)`
- `project.rename` — 名前を変更（プロジェクト）  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow"|"playlist", "id": id, "name": string}`
- `project.setDescription` — 説明を設定（プロジェクト）  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow", "id": id, "description": string}`
- `project.createFolder` — フォルダーを作成（プロジェクト）  
  `{"name"?: string, "parent"?: folder id}`
- `project.renameFolder` — フォルダーの名前を変更（プロジェクト）  
  `{"folder": id, "name": string}`
- `project.removeFolder` — フォルダーを削除（プロジェクト）  
  `{"folder": id}`
- `project.moveToFolder` — フォルダーに移動（プロジェクト）  
  `{"id": item or folder id, "folder": folder id | null}`
- `project.check` — プロジェクトをチェック（プロジェクト）。取り消せない  
  `{}`
- `project.inspect` — プロジェクトを調べる（プロジェクト）。取り消せない  
  `{}`

## 25.3 取り消しとやり直し (`edit`)

- `edit.undo` — 取り消し（編集）。Ctrl+Z（Mac は ⌘Z）。取り消せない  
  `{"steps"?: 1..100}`
- `edit.redo` — やり直し（編集）。Ctrl+Shift+Z（Mac は ⇧⌘Z）。取り消せない  
  `{"steps"?: 1..100}`

## 25.4 アセット (`asset`)

- `asset.import` — アセットを読み込み（アセット）  
  `{"path": string}`
- `asset.setPath` — アセットのファイルを置換（アセット）  
  `{"asset": id, "path": "file", "others": bool (also finds the project's other missing files, where they stood beside the old one)}`
- `asset.list` — アセットの一覧（アセット）。取り消せない  
  `{}`
- `asset.getMetadata` — アセットのメタデータ（アセット）。取り消せない  
  `{"asset": id}`
- `asset.setMetadata` — アセットのメタデータを書き込み（アセット）。取り消せない  
  `{"asset": id, "fields": {"dc:title"?: string, "dc:creator"?: "name; name", "xmp:Rating"?: "-1".."5", "xmpRights:Marked"?: "True" | "False", …: the properties the Metadata panel edits (prefix:name); an empty string removes one}}`
- `asset.compositions` — EffectCraft プロジェクトのコンポジション（アセット）。取り消せない  
  `{"asset": id}`
- `asset.setComposition` — アセットのコンポジションを選択（アセット）  
  `{"asset": id, "composition": string | null}`
- `asset.locateTranscoded` — トランスコードしたファイルの場所を表示（ファイル ▸ トランスコードしたファイルの場所を表示）  
  `{"asset": id, "disc": "dvd" | "bluray", "video": string | null (null: forget), "audio"?: string}`
- `asset.setTranscode` — トランスコード設定（アセット）  
  `{"asset": id, "kbps": number | null (null: automatic), "mode"?: "vbr" | "vbr2Pass" | "cbr" (VBR 1 pass / VBR 2 pass / CBR), "audio"?: "dolbyDigital" | "pcm" (the DVD's sound), "preset"?: string | null (the name of the DVD quality preset chosen), "film"?: bool (23.976 film shown by 3:2 pulldown, for an NTSC DVD; with its own rate only), "quality"?: 1-5 (how hard the encoder looks for movement: 5 for high quality, 2 for low; with its own rate only; left out: unchanged, 5 when automatic)}`
- `asset.setBlurayTranscode` — トランスコード設定 (Blu-ray)（アセット）  
  `{"asset": id, "kbps": number | null (null: automatic), "maxKbps"?: number (the peak; left out: kbps), "preset"?: string (the name of a quality preset), "video"?: "1080p23.976" | "1080p24" | "1080i59.94" | "1080i50" | "1440p23.976" | "1440p24" | "1440i59.94" | "1440i50" | "720p59.94" | "720p50" | "720p23.976" | "720p24" | null (the format of this video's title on an HD Blu-ray; null: the project settings, codec included; left out: unchanged), "codec"?: "h264" | "mpeg2" | null (the codec of this video's title on an HD Blu-ray; null: the project's; left out: unchanged), "quality"?: 1-5 (MPEG-2 quality; 3 for long-form presets; left out: 5), "mode"?: "vbr" | "vbr2Pass" | "cbr" (how the rate is kept; left out: vbr)}`
- `asset.fitsBluray` — Blu-ray の形式にそのまま合うか（アセット）。取り消せない  
  `{"asset": id, "video": "sd" | "1080p23.976" | "1080p24" | "1080i59.94" | "1080i50" | "1440p23.976" | "1440p24" | "1440i59.94" | "1440i50" | "720p59.94" | "720p50" | "720p23.976" | "720p24"} → {"fits": bool (whether this video goes into a title of that format without transcoding)}`
- `asset.setRendering` — レンダリングの設定 (最高レンダリング画質、フレームブレンド)（アセット）  
  `{"asset": id, "maxRenderQuality"?: bool (Use Maximum Render Quality: scaling with a Lanczos filter, stretched by the scale when scaling down), "frameBlend"?: bool (Use Frame Blending: a picture that falls between two frames of the source mixes them by nearness)} (what is left out stays as it is)`
- `asset.setIgnoreAlpha` — 素材を解釈 (アルファチャンネルを無視)（アセット）  
  `{"asset": id, "ignore": bool}`
- `asset.setPixelAspect` — 素材を解釈（アセット）  
  `{"asset": id, "aspect": [width, height] | null (null: the file's pixel aspect ratio)}`
- `asset.pixelAspect` — ピクセル縦横比（アセット）。取り消せない  
  `{"asset": id}`
- `asset.pending` — 読み込み中のアセットを確認（アセット）。取り消せない  
  `{}`
- `asset.probe` — アセットの長さを調べる（アセット）。取り消せない  
  `{"asset": id, "wait": bool (default true; false: when not open yet, opens it in the background and returns {"pending": true})}`
- `asset.thumbnail` — アセットのサムネイルを作成（アセット）。取り消せない  
  `{"asset": id, "edge"?: 16..=1920 (the longer side at most; default 128)}`
- `asset.saveFrame` — フレームをファイルとして保存（アセット）。取り消せない  
  `{"asset": id, "seconds": f64, "path": "….png"}`
- `asset.frame` — アセットのフレームを取り出す（アセット）。取り消せない  
  `{"asset": id, "seconds": f64, "bright"?: bool, "poster"?: bool, "bars"?: bool, "width"?: n, "height"?: n (the frame to fit it in, with bands), "wait"?: bool (default true; false: when not open yet, opens it in the background and returns {"pending": true})}`
- `asset.transcodeStatus` — アセットのトランスコードの状態（アセット）。取り消せない  
  `{"output"?: "folder" | "iso" | "ddp", "path"?: string}`

## 25.5 タイムライン (`timeline`)

- `timeline.import` — タイムラインとして読み込み（ファイル ▸ 読み込み）  
  `{"paths": [string]} → {"assets": [id], "timelines": [id], "soundLeftOut"?, "soundAsItIs"?, "subtitlesLeftOut"? (as timeline.create gives)}`
- `timeline.create` — タイムラインを作成（タイムライン）  
  `{"asset"?: id (left out: an empty timeline), "name"?: string} → {"timeline", "soundLeftOut"?: [string] (sound of the video that no disc takes and DiscCraft cannot decode, such as Dolby TrueHD: it has no track), "soundAsItIs"?: [string] (DTS: its track goes on the disc as it is and is not heard before), "subtitlesLeftOut"?: [{"format", "language", "why"}] (subtitle tracks of the video that the timeline did not get: "format" for one that is not read, such as DVB or ARIB, "nothing" for an empty or damaged one, "full" past 32)}`
- `timeline.addChapter` — チャプターを追加（タイムライン）。C  
  `{"timeline": id, "timecode"?: "HH:MM:SS;FF", "time"?: ticks, "name"?: string}`
- `timeline.appendVideo` — ビデオクリップを追加（タイムライン）  
  `{"timeline": id, "asset": id} → {"clip", "chapter", "audioTrack": number or null, "time", "timecode", "soundLeftOut"?, "soundAsItIs"?, "subtitlesLeftOut"? (as timeline.create gives), "soundNotJoined"?: true (its sound or that of the clips before is DTS, and the other is not)}`
- `timeline.removeVideo` — ビデオクリップを削除（タイムライン）  
  `{"timeline": id, "clip": index (1 = the second clip), "ripple"?: bool (false: its place is left empty)}`
- `timeline.trimVideo` — ビデオクリップをトリム（タイムライン）  
  `{"timeline": id, "clip": index, "edge": "in" | "out", "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.moveVideo` — ビデオクリップを移動（タイムライン）  
  `{"timeline": id, "clip": index, "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.clips` — ビデオクリップの一覧。取り消せない  
  `{"timeline": id}`
- `timeline.removeChapter` — チャプターを削除（タイムライン）  
  `{"timeline": id, "chapter": index}`
- `timeline.moveChapter` — チャプターを移動（タイムライン）  
  `{"timeline": id, "chapter": index, "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.renameChapter` — チャプターの名前を変更（タイムライン）  
  `{"timeline": id, "chapter": index, "name": string}`
- `timeline.setPosterFrame` — ポスターフレームを設定（タイムライン）  
  `{"timeline": id, "chapter": index, "time"?: ticks | null, "timecode"?: string}`
- `timeline.setEndAction` — 終了時の動作を設定（タイムライン）  
  `{"timeline": id, "target": Link}`
- `timeline.setParentalLevel` — ペアレンタルレベルを設定（タイムライン）  
  `{"timeline": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `timeline.setParentalAlternative` — 許可されないときの再生を設定（タイムライン）  
  `{"timeline": id, "target": Link (not set: stop)}`
- `timeline.setParentalChapter` — チャプターのペアレンタルの代替を設定（タイムライン）  
  `{"timeline": id, "chapter": from 0 (the chapter's number - 1), "level": 2-8 (players below this level play the alternative) | null (no alternative), "asset"?: id (the alternative video; needed with level)}`
- `timeline.setMenuRemote` — リモコンメニューを設定（タイムライン）  
  `{"timeline": id, "target": Link}`
- `timeline.setPopupMenu` — ポップアップメニューを設定（タイムライン）  
  `{"timeline": id, "menu": id | null}`
- `timeline.list` — タイムラインの一覧（タイムライン）。取り消せない  
  `{}`
- `timeline.addAudioTrack` — オーディオトラックを追加（タイムライン）  
  `{"timeline": id, "asset": id, "language"?: string, "stream"?: number (the file's sound stream, 0 = its first)}`
- `timeline.addSubtitleTrack` — 字幕トラックを追加（タイムライン）  
  `{"timeline": id, "asset": id (.srt), "language"?: string, "stream"?: number (a VobSub's language, 0 = the file's first; without it every language of the file becomes a track)} → {"track", "tracks"}`
- `timeline.importSourceChapters` — ソースのチャプターをチャプターポイントに（タイムライン）  
  `{"timeline": id, "replace"?: bool (replaces the chapter points there are)} → {"added", "skipped"} (the chapters in an mkv or mp4)`
- `timeline.importSourceSubtitles` — ビデオ内の字幕を字幕トラックに（タイムライン）  
  `{"timeline": id} → {"added", "extended", "there", "skipped", "subtitlesLeftOut"? (as timeline.create gives)} (the subtitles in the files of all the clips: an mkv's, and an mp4 / mov's text and VobSub tracks, are taken out to .srt / .sup / .idx in '<project>.subtitles' and added as subtitle tracks, one for each language; a track that has some of them from before is extended, and one that has them all is left as it is (there); a DVD draws PGS in its four colours, a Blu-ray makes VobSub PGS)`
- `timeline.importFilmCraftMarkers` — FilmCraft のマーカーをチャプターに（タイムライン）  
  `{"timeline": id, "path": string (.fcproj), "sequence"?: string, "all"?: bool}`
- `timeline.setSubtitleColors` — タイムラインのカラーセットを設定（タイムライン）  
  `{"timeline": id, "groups": [{"fill": [r, g, b], "fillOpacity"?: 0-100, "stroke": [r, g, b], "strokeOpacity"?: 0-100, "antialias"?: [r, g, b], "antialiasOpacity"?: 0-100} x 3] | null}`
- `timeline.setSubtitleGroup` — 字幕トラックのカラーグループを設定（タイムライン）  
  `{"timeline": id, "track": index, "group": 1-3}`
- `timeline.removeSubtitleTrack` — 字幕トラックを削除（タイムライン）  
  `{"timeline": id, "track": index}`
- `timeline.setAspect` — タイムラインの縦横比を設定（タイムライン）  
  `{"timeline": id, "aspect": "4:3" | "16:9" | null (the disc's)}`
- `timeline.setOverride` — 上書きを設定（タイムライン）  
  `{"timeline": id, "target": Link | null}`
- `timeline.setUserOps` — ユーザー操作を設定（タイムライン）  
  `{"timeline": id, "prohibited": ["fastForward", ...]}`
- `timeline.trimAudio` — オーディオクリップをトリム（タイムライン）  
  `{"timeline": id, "track": index, "clip"?: number (0 = the first clip), "edge": "in" | "out", "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.moveAudio` — オーディオクリップを移動（タイムライン）  
  `{"timeline": id, "track": index, "clip"?: number (0 = the first clip), "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.setAudioStream` — オーディオトラックのストリームを設定（タイムライン）  
  `{"timeline": id, "track": index, "stream": number (the file's sound stream, 0 = its first)}`
- `timeline.setTrackLanguage` — トラックの言語を設定（タイムライン）  
  `{"timeline": id, "kind": "audio"|"subtitle", "track": index, "language": "ja" (ISO 639-1, or "")}`
- `timeline.addAudioClip` — オーディオクリップを追加（タイムライン）  
  `{"timeline": id, "track": index, "asset": id, "timecode"?: "HH:MM:SS;FF", "time"?: ticks (left out: after the last clip)}`
- `timeline.removeAudioClip` — オーディオクリップを削除（タイムライン）  
  `{"timeline": id, "track": index, "clip": number (0 = the first clip)}`
- `timeline.removeAudioTrack` — オーディオトラックを削除（タイムライン）  
  `{"timeline": id, "track": index}`
- `timeline.importBluray` — Blu-ray から読み込み（ファイル ▸ 読み込み）  
  `{"path": string, "playlist"?: number (default: the longest), "name"?: string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"timeline", "playlist", "clips", "chapters", "audioTracks", "audioLeftOut": [string], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job], "assets": [id], "existing": bool (a timeline of the same clips was there already)}`
- `timeline.addBluraySubtitle` — Blu-ray の字幕を字幕トラックに（タイムライン）  
  `{"job": job (one of subtitleJobs, after it is taken out)} → {"asset", "track", "kind": "subtitle" | "audio"}`

## 25.6 字幕 (`subtitle`)

- `subtitle.cues` — 字幕の一覧（タイムライン）。取り消せない  
  `{"asset": id, "timeline"?: id, "track"?: index (the times on that timeline, whose clips may have been trimmed or moved; left out: the file's own)}`
- `subtitle.addCue` — 字幕を追加（タイムライン）  
  `{"asset": id, "start": ticks, "end"?: ticks, "text"?: string, "timeline"?: id, "track"?: index (the times are those on that timeline; left out: the file's own)}`
- `subtitle.setCue` — 字幕を変更（タイムライン）  
  `{"asset": id, "cue": index, "start"?: ticks, "end"?: ticks, "text"?: string, "group"?: 1-3 | null, "stroke"?: "none" | "thin" | "medium" | "thick" | "extraThick" | null, "align"?: 0-100 | null, "justify"?: "left" | "center" | "right" | null, "timeline"?: id, "track"?: index (the times are those on that timeline; left out: the file's own)}`
- `subtitle.removeCue` — 字幕を削除（タイムライン）  
  `{"asset": id, "cue": index}`
- `subtitle.readImageScript` — 画像スクリプトを読む（タイムライン）。取り消せない  
  `{"path": string, "fab"?: bool (a FAB image script), "folder"?: string (a FAB script's pictures; default: the script's folder)}`
- `subtitle.importImageScript` — 字幕を読み込み (画像スクリプト)（タイムライン）  
  `{"path": string, "fab"?: bool, "folder"?: string, "background"?: "#rrggbb", "fill"?: "#rrggbb", "outline"?: "#rrggbb" (default: guessed from the first picture), "offset"?: ticks (Relative: added to every timecode)}`
- `subtitle.exportSrt` — 字幕を書き出し（タイムライン）。取り消せない  
  `{"asset": id, "path": string (.txt: Encore's text script, otherwise SRT), "timeline"?: id, "track"?: index (the subtitles as that timeline shows them; left out: as the file has them)}`

## 25.7 字幕のカラーセット (`colorset`)

- `colorset.save` — 字幕のカラーセットに名前を付けて保存（タイムライン）  
  `{"name": string, "timeline"?: id, "slideshow"?: id}`
- `colorset.apply` — 字幕のカラーセットを適用（タイムライン）  
  `{"name": string, "timeline"?: id, "slideshow"?: id}`
- `colorset.delete` — 字幕のカラーセットを削除（タイムライン）  
  `{"name": string}`
- `colorset.export` — 字幕のカラーセットを書き出し（タイムライン）。取り消せない  
  `{"timeline"?: id, "slideshow"?: id, "path": string}`
- `colorset.import` — 字幕のカラーセットを読み込み（タイムライン）  
  `{"timeline"?: id, "slideshow"?: id, "path": string}`

## 25.8 スライドショー (`slideshow`)

- `slideshow.import` — スライドショーとして読み込み（ファイル ▸ 読み込み）  
  `{"paths": [string]}`
- `slideshow.create` — スライドショーを作成（スライドショー）  
  `{"name"?: string, "slideSeconds"?: number}`
- `slideshow.addSlide` — スライドを追加（スライドショー）  
  `{"slideshow": id, "asset": id, "seconds"?: number}`
- `slideshow.setSlideDuration` — スライドの長さを設定（スライドショー）  
  `{"slideshow": id, "slide": index, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setSlideScale` — スライドの拡大・縮小を設定（スライドショー）  
  `{"slideshow": id, "slide": index, "scale": "scaleAndMatte" | "scaleAndCrop" | "noScale"}`
- `slideshow.setSlideSubtitle` — スライドの字幕を作成（スライドショー）  
  `{"slideshow": id, "slide": index, "on"?: bool, "name"?: bool, "description"?: bool, "stroke"?: "none" | "thin" | "medium" | "thick" | "extraThick", "align"?: 0-100, "group"?: 1-3}`
- `slideshow.setSlideText` — スライドの名前と説明を設定（スライドショー）  
  `{"slideshow": id, "slide": index, "name"?: string, "description"?: string}`
- `slideshow.setSlideTransition` — スライドのトランジションを設定（スライドショー）  
  `{"slideshow": id, "slide": index, "kind": "none" | "crossDissolve" | "dipToBlack" | "wipe" | null, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setTransition` — スライドショーのトランジションを設定（スライドショー）  
  `{"slideshow": id, "kind"?: "none" | "crossDissolve" | "dipToBlack" | "wipe", "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setSubtitleColors` — スライドショーの字幕のカラーセットを設定（スライドショー）  
  `{"slideshow": id, "groups": [{"fill": [r, g, b], "fillOpacity"?: 0-100, "stroke": [r, g, b], "strokeOpacity"?: 0-100, "antialias"?: [r, g, b], "antialiasOpacity"?: 0-100} x 3] | null}`
- `slideshow.setSlideEffect` — スライドのパンとズームを設定（スライドショー）  
  `{"slideshow": id, "slide": index, "on"?: bool, "pan"?: "none" | "left" | "right" | "up" | "down", "zoom"?: "in" | "out" | "none"}`
- `slideshow.setRandomPanZoom` — スライドショーのランダムなパンとズームを設定（スライドショー）  
  `{"slideshow": id, "on": bool}`
- `slideshow.setManualAdvance` — スライドショーの手動で進めるを設定（スライドショー）  
  `{"slideshow": id, "manual": bool, "slide"?: index (that slide only; without it, the whole slideshow)}`
- `slideshow.setDefaultDuration` — スライドショーのスライドの長さを設定（スライドショー）  
  `{"slideshow": id, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.removeSlide` — スライドを削除（スライドショー）  
  `{"slideshow": id, "slide": index}`
- `slideshow.setAudio` — オーディオを設定（スライドショー）  
  `{"slideshow": id, "asset"?: id | null}`
- `slideshow.addAudioClip` — スライドショーにオーディオを追加（スライドショー）  
  `{"slideshow": id, "asset": id}`
- `slideshow.removeAudioClip` — スライドショーのオーディオを削除（スライドショー）  
  `{"slideshow": id, "index": n}`
- `slideshow.setAudioOptions` — スライドショーのオーディオの設定（スライドショー）  
  `{"slideshow": id, "loop"?: bool, "fit"?: bool}`
- `slideshow.setParentalLevel` — ペアレンタルレベルを設定（スライドショー）  
  `{"slideshow": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `slideshow.setEndAction` — 終了時の動作を設定（スライドショー）  
  `{"slideshow": id, "target": Link}`
- `slideshow.setOverride` — 上書きを設定（スライドショー）  
  `{"slideshow": id, "target"?: Link} (where to go when the title the end action plays is over)`
- `slideshow.setMenuRemote` — リモコンメニューを設定（スライドショー）  
  `{"slideshow": id, "target": Link} (DVD; "lastMenu" unless it is set)`
- `slideshow.setUserOps` — ユーザー操作を設定（スライドショー）  
  `{"slideshow": id, "prohibited": [op]}`
- `slideshow.list` — スライドショーの一覧（スライドショー）。取り消せない  
  `{}`

## 25.9 プレイリスト (`playlist`)

- `playlist.create` — プレイリストを作成（プレイリスト）  
  `{"name"?: string, "items"?: [id]}`
- `playlist.addItem` — 項目を追加（プレイリスト）  
  `{"playlist": id, "timeline"?: id, "slideshow"?: id, "chapterPlaylist"?: id, "target"?: Link, "at"?: index}`
- `playlist.moveItem` — 項目を移動（プレイリスト）  
  `{"playlist": id, "from": index, "to": index}`
- `playlist.removeItem` — 項目を削除（プレイリスト）  
  `{"playlist": id, "item": index}`
- `playlist.setEndAction` — 終了時の動作を設定（プレイリスト）  
  `{"playlist": id, "target": Link}`
- `playlist.list` — プレイリストの一覧（プレイリスト）。取り消せない  
  `{}`

## 25.10 チャプタープレイリスト (`chapterplaylist`)

- `chapterplaylist.create` — チャプタープレイリストを作成（チャプタープレイリスト）  
  `{"timeline": id, "name"?: string, "chapters"?: [index]}`
- `chapterplaylist.addChapter` — チャプターを追加（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "chapter": index | "chapters": [index, ...], "at"?: index} → {"entry", "entries"} (chapters: in one step, in this order)`
- `chapterplaylist.removeEntry` — エントリーを削除（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "entry": index}`
- `chapterplaylist.moveEntry` — エントリーを移動（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "from": index, "to": index}`
- `chapterplaylist.setParentalLevel` — ペアレンタルレベルを設定（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `chapterplaylist.setEndAction` — 終了時の動作を設定（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "target": Link}`
- `chapterplaylist.setOverride` — 上書きを設定（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "target"?: Link}`
- `chapterplaylist.setOrder` — 再生の種類を設定（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "order": "sequential" | "random" | "shuffle"}`
- `chapterplaylist.setUserOps` — ユーザー操作を設定（チャプタープレイリスト）  
  `{"chapterPlaylist": id, "prohibited": [op]}`
- `chapterplaylist.list` — チャプタープレイリストの一覧（チャプタープレイリスト）。取り消せない  
  `{}`

## 25.11 メニュー (`menu`)

- `menu.importBluray` — Blu-ray のメニューを読み込み（ファイル ▸ 読み込み）  
  `{"path": string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"menu", "buttons", "timelines": [id], "leftOut": [string], "assets": [id], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job]}`
- `menu.setAspect` — メニューの縦横比を設定（メニュー）  
  `{"menu": id, "aspect": "4:3" | "16:9"}`
- `menu.setRichHighlights` — リッチカラーのハイライトを変更（メニュー）  
  `{"menu": id, "on": bool}`
- `menu.addPage` — 新規ページを追加（メニュー）  
  `{"menu": id}`
- `menu.replace` — メニューを置換（メニュー）  
  `{"menu": id, "path"?: "menu.psd", "preset"?: string, "spec"?: MenuSpec}`
- `menu.import` — メニューとして読み込み（ファイル ▸ 読み込み）  
  `{"path": "menu.psd", "popup"?: bool, "pageOf"?: id}`
- `menu.fillChapterIndex` — チャプターインデックスを作成（メニュー）  
  `{"menu": id}`
- `menu.fillChapterIndexPages` — 複数ページのチャプターインデックスを作成（メニュー）  
  `{"menu": id}`
- `menu.applyPsd` — PSD をメニューに反映（メニュー）  
  `{"menu": id, "path": "menu.psd"}`
- `menu.applyMotion` — モーションをメニューに反映（メニュー）  
  `{"menu": id, "path": "menu.mp4"}`
- `menu.setUserOps` — メニューのユーザー操作を設定（メニュー）  
  `{"menu": id, "prohibited": ["buttonSelect", ...]}`
- `menu.create` — メニューを作成（メニュー）  
  `{"name"?: string}`
- `menu.setBackground` — 背景を設定（メニュー）  
  `{"menu": id, "color"?: "#RRGGBB", "asset"?: id, "video"?: id, "seconds"?: 1..30} (a menu made from a PSD keeps it over the video)`
- `menu.setColors` — 色を設定（メニュー）  
  `{"menu": id, "text"?: "#RRGGBB", "highlight"?: "#RRGGBB"}`
- `menu.addButton` — ボタンを追加（メニュー）  
  `{"menu": id, "label": string, "target"?: Link, "rect"?: {"x": int, "y": int, "w": int, "h": int}}`
- `menu.removeButton` — ボタンを削除（メニュー）  
  `{"menu": id, "button": index}`
- `menu.setDefaultButton` — 既定のボタンを設定（メニュー）  
  `{"menu": id, "button": index}`
- `menu.setOverride` — メニューの上書きを設定（メニュー）  
  `{"menu": id, "target": Link | null}`
- `menu.setPopup` — Blu-ray ポップアップメニューとして設定（メニュー）  
  `{"menu": id, "on": bool}`
- `menu.setPopupBackground` — ポップアップの背景を設定（メニュー）  
  `{"menu": id, "timeline": id | null, "timecode"?: "00;00;10;00"}`
- `menu.setLoops` — ループ回数を設定（メニュー）  
  `{"menu": id, "loops": "once" | "forever" | 2..9999 | null}`
- `menu.setAnimateButtons` — モーションボタンを変更（メニュー）  
  `{"menu": id, "on": bool}`
- `menu.setLoopPoint` — ループポイントを設定（メニュー）  
  `{"menu": id, "timecode": "00;00;02;00" | null}`
- `menu.setAudio` — メニューのオーディオを設定（メニュー）  
  `{"menu": id, "asset": id | null}`
- `menu.setEndAction` — メニューの終了時の動作を設定（メニュー）  
  `{"menu": id, "target": Link}`
- `menu.setDuration` — メニューの長さを設定（メニュー）  
  `{"menu": id, "seconds": 1..254 | null}`
- `menu.setColorSet` — メニューのカラーセットを設定（メニュー）  
  `{"menu": id, "group": 1..3, "selected"?: "#RRGGBB", "activated"?: "#RRGGBB"}`
- `menu.setButtonOffset` — ボタンの番号のオフセットを設定（メニュー）  
  `{"menu": id, "offset": 0..35}`
- `menu.setAutoRoute` — ボタンのルートを自動設定（メニュー）  
  `{"menu": id, "on": bool}`
- `menu.list` — メニューの一覧（メニュー）。取り消せない  
  `{}`
- `menu.replaceColorSet` — メニューのカラーセットを置換（メニュー）  
  `{"menu": id, "colorSet": {"groups": [{"selected": [r, g, b], "activated": [r, g, b], "selectedOpacity"?: 0..100, "activatedOpacity"?: 0..100, "sameActivated"?: bool, "more"?: [{"selected": [r, g, b], "selectedOpacity"?: 0..100, "activated": [r, g, b], "activatedOpacity"?: 0..100} x 2]} x 3], "normal"?: {"color": [r, g, b], "opacity": 0..100}, "normalMore"?: [{"color": [r, g, b], "opacity": 0..100} x 2]} | null}`
- `menu.addText` — テキストを追加（メニュー）  
  `{"menu": id, "text": string, "x": n, "y": n, "size"?: 8..200, "color"?: "#RRGGBB", "vertical"?: bool (vertical text), "boxWidth"?: 16..4096 (paragraph text's width), "font"?: string | null, "fontStyle"?: string | null, and the character settings of menu.setText (bold, align, tracking, …)}`
- `menu.placeText` — テキストを配置（メニュー）  
  `{"menu": id, "text": MenuText (a text object as a project keeps it: a Library text item), "x"?: n, "y"?: n (its top left corner; else its own)}`
- `menu.setText` — テキストを変更（メニュー）  
  `{"menu": id, "index": n, "text"?: string, "x"?: n, "y"?: n, "size"?: 8..200, "color"?: "#RRGGBB" | null, "font"?: string | null, "fontStyle"?: string | null, "bold"?: bool, "italic"?: bool, "underline"?: bool, "strikethrough"?: bool, "caps"?: "normal" | "all" | "small", "align"?: "left" | "center" | "right" | "justify", "tracking"?: -1000..1000, "linePitch"?: 1..1000 | null (auto, 120 % of the size), "leading"?: -100..200, "kerning"?: true (metrics) | false | -1000..1000 (1/1000 em), "baseline"?: -100..100, "verticalScale"?: 1..1000, "horizontalScale"?: 1..1000, "script"?: "normal" | "superscript" | "subscript", "antialias"?: "none" | "crisp" | "strong" | "smooth" | "sharp", "tsume"?: 0..100, "mojikumi"?: "none" | "punctuationHalf" | "lineEndHalf" | "lineEndFull" | "punctuationFull", "kinsoku"?: "none" | "weak" | "strong", "kinsokuMethod"?: "pushInFirst" | "pushOutFirst" | "pushOutOnly", "hangingPunctuation"?: bool, "vertical"?: bool, "boxWidth"?: 16..4096 | null, "boxHeight"?: 16..4096 | null (a paragraph text's height: the lines past it are not drawn), "from"?: n, "to"?: n (characters from..to of the text, counted in characters: size, color, font, fontStyle, bold, italic, underline, strikethrough, caps, tracking and baseline are set for them alone, null going back to the text's; the other fields for the whole text. Without them those fields are set for every character)}`
- `menu.setLabelFont` — ボタンのテキストのフォントを設定（メニュー）  
  `{"menu": id, "font": string | null}`
- `menu.removeText` — テキストを削除（メニュー）  
  `{"menu": id, "index": n}`
- `menu.threadText` — 文字を別の枠へ続ける（メニュー）  
  `{"menu": id, "index": n (a horizontal paragraph text, or the last frame of a threaded text), "to"?: n (a paragraph text of its own: its text goes on at the end, on a line of its own; else a new frame of the same size), "x"?: n, "y"?: n (the new frame's top left corner; else to the right of the frame, or under it)}`
- `menu.unthreadText` — 枠のつながりを外す（メニュー）  
  `{"menu": id, "index": n (any frame of the threaded text)} → {"removed": [n] (the empty frames that went, by their index before)}`
- `menu.setShadow` — ドロップシャドウを設定（オブジェクト）  
  `{"menu": id, "text" | "button" | "graphic": index, "shadow": {"color"?: "#RRGGBB", "opacity"?: 0..100, "angle"?: 0..359, "distance"?: 0..100, "size"?: 0..100, "spread"?: 0..100} | null}`
- `menu.applyStyle` — スタイルを適用（オブジェクト）  
  `{"menu": id, "text" | "button" | "graphic": index, "style": {"size"?, "color"?, "font"?, "fontStyle"?, "bold"?, … (the character settings of menu.setText), "shadow"?: {…} | null, "effects"?: {…} | null (an image's or a shape's layer effects)}}`
- `menu.styleOf` — スタイルを取り出す（オブジェクト）。取り消せない  
  `{"menu": id, "text" | "button" | "graphic": index}`
- `menu.orient` — 反転 / 回転（オブジェクト）  
  `{"menu": id, "texts"?: [index], "buttons"?: [index], "graphics"?: [index], "flip"?: "horizontal" | "vertical", "rotate"?: 90 | 180 | 270}`
- `menu.setAngle` — 角度を設定（オブジェクト）  
  `{"menu": id, "texts"?: [index], "graphics"?: [index], "buttons"?: [index], "degrees": number (clockwise, in steps of 0.1°)}`
- `menu.addGuide` — ガイドを追加（メニュー）  
  `{"menu": id, "orientation": "horizontal" | "vertical", "position": n}`
- `menu.moveGuide` — ガイドを移動（メニュー）  
  `{"menu": id, "index": n, "position": n}`
- `menu.removeGuide` — ガイドを削除（メニュー）  
  `{"menu": id, "index": n}`
- `menu.clearGuides` — ガイドを消去（メニュー）  
  `{"menu": id}`
- `menu.setLayer` — レイヤーの表示 / ロックを設定（メニュー）  
  `{"menu": id, "kind": "button" | "text" | "graphic", "index": n, "hidden"?: bool, "locked"?: bool}`
- `menu.addImage` — 画像を配置（メニュー）  
  `{"menu": id, "asset": id, "x"?: n, "y"?: n, "w"?: n, "h"?: n, "opacity"?: 1..100}`
- `menu.placePsdButton` — PSD のボタンを配置 (ライブラリのボタン)（メニュー）  
  `{"menu": id, "path": "button.psd", "x"?: n, "y"?: n (the PSD's top left goes there; left out: centred)} → {"graphic": index, "button": index}`
- `menu.addShape` — シェイプを配置（メニュー）  
  `{"menu": id, "shape": "rectangle" | "roundedRectangle" | "ellipse", "color"?: "#RRGGBB", "x"?: n, "y"?: n, "w"?: n, "h"?: n, "opacity"?: 1..100}`
- `menu.placeLayers` — レイヤーを配置 (ライブラリのレイヤーセット / 置換レイヤー)（メニュー）  
  `{"menu": id, "graphics": [a menu graphic (as the project file holds it), ...] (bottom first), "x"?: n, "y"?: n (the top left of them all goes there; left out: where they were)} → {"graphics": [index, ...]}`
- `menu.setEffects` — レイヤー効果を設定（オブジェクト）  
  `{"menu": id, "graphic" | "text" | "button": index (an image or a shape / a text / a button's text), "effects": {"stroke"?: {"size", "color": [r, g, b], "opacity"}, "outerGlow"? / "innerGlow"?: {"size", "spread", "color", "opacity"}, "bevel"?: {"size", "angle", "highlight", "shadow"}, "overlay"?: {"color", "opacity"}} | null (none)}`
- `menu.setGraphic` — グラフィックを変更（メニュー）  
  `{"menu": id, "index": n, "x"?: n, "y"?: n, "w"?: n, "h"?: n, "color"?: "#RRGGBB", "shape"?: string, "asset"?: id, "opacity"?: 1..100, "replacement"?: bool (Encore's replacement layer)}`
- `menu.moveGraphic` — グラフィックの順序を変更（メニュー）  
  `{"menu": id, "from": n, "to": n}`
- `menu.convertToButton` — ボタンに変換（メニュー）。Ctrl+B（Mac は ⌘B）  
  `{"menu": id, "text"?: n, "graphic"?: n}`
- `menu.convertToObject` — オブジェクトに変換（メニュー）  
  `{"menu": id, "button": n}`
- `menu.removeGraphic` — グラフィックを削除（メニュー）  
  `{"menu": id, "index": n}`
- `menu.pasteButtons` — ボタンを貼り付け（編集）  
  `{"menu": id, "buttons": [{"label": string, "rect": {"x": int, "y": int, "w": int, "h": int}, "target"?: Link, "autoActivate"?: bool, "button"?: Button (the whole button copied, as a project saves it; placed at rect)}]}`
- `menu.removeButtons` — ボタンを削除 (複数)（編集）  
  `{"menu": id, "buttons": [index]}`
- `menu.reorderButtons` — ボタンの番号を並べ替え（メニュー）  
  `{"menu": id, "order": [index]}`
- `menu.arrangeButtons` — 重ね順（オブジェクト）  
  `{"menu": id, "buttons": [index], "arrange": "front" | "forward" | "backward" | "back"}`
- `menu.alignButtons` — 整列（オブジェクト）  
  `{"menu": id, "buttons": [index], "align": "left" | "center" | "right" | "top" | "middle" | "bottom", "safeArea"?: bool}`
- `menu.distributeButtons` — 分布（オブジェクト）  
  `{"menu": id, "buttons": [index], "axis": "horizontal" | "vertical", "safeArea"?: bool}`

## 25.12 ボタン (`button`)

- `button.setLabelOffset` — ボタンのテキストの位置を設定（ボタン）  
  `{"menu": id, "button": index, "x": int, "y": int} (the offset from where it was; outside the button, the button grows)`
- `button.setThumbnailOffset` — ボタンのビデオサムネイルの位置を設定（ボタン）  
  `{"menu": id, "button": index, "x": int, "y": int} (the offset from where it was; outside the button, the button grows)`
- `button.setThumbnailArea` — ボタンのビデオサムネイルの範囲を設定（ボタン）  
  `{"menu": id, "button": index, "area": {"x": int, "y": int, "w": int, "h": int}} (frame coordinates, inside the button)`
- `button.setRect` — ボタンの位置と大きさを設定（ボタン）  
  `{"menu": id, "button": index, "rect": {"x": int, "y": int, "w": int, "h": int}}`
- `button.setLink` — リンクを設定（ボタン）  
  `{"menu": id, "button": index, "target": Link}`
- `button.setStreams` — ボタンのオーディオ / 字幕を設定（ボタン）  
  `{"menu": id, "button": index, "audio"?: 1..8 | null, "subtitle"?: 1..32 | "off" | null}`
- `button.setKind` — ボタンの種類を設定（ボタン）  
  `{"menu": id, "button": index, "kind": "normal" | "chapter" | "next" | "previous" | "main"}`
- `button.setTextSubpicture` — テキストサブピクチャの作成を設定（ボタン）  
  `{"menu": id, "button": index, "on": bool}`
- `button.createSubpicture` — サブピクチャを作成（ボタン）  
  `{"menu": id, "buttons": [index, ...]}`
- `button.pasteSubpicture` — サブピクチャとして貼り付け（編集）。Shift+Ctrl+V（Mac は ⇧⌘V）  
  `{"menu": id, "button": index, "graphic": a menu graphic (as the project file holds it)}`
- `button.setSubpicture` — ボタンのサブピクチャを設定（ボタン）  
  `{"menu": id, "button": index, "path": "highlight.png" | null}`
- `button.setTransition` — ボタンのトランジションを設定（ボタン）  
  `{"menu": id, "button": index, "asset": video asset id | null}`
- `button.setOverride` — ボタンの上書きを設定（ボタン）  
  `{"menu": id, "button": index, "target": Link | null}`
- `button.setLabel` — ラベルを設定（ボタン）  
  `{"menu": id, "button": index, "label": string}`
- `button.setRoutes` — ボタンのルートを設定（ボタン）  
  `{"menu": id, "button": index, "up"?: n, "down"?: n, "left"?: n, "right"?: n}`
- `button.setName` — ボタンの名前を設定（ボタン）  
  `{"menu": id, "button": index, "name": string}`
- `button.setNameOptions` — ボタンの名前の同期を設定（ボタン）  
  `{"menu": id, "button": index, "syncName"?: bool, "nameFromLink"?: bool}`
- `button.setHighlightGroup` — ボタンのハイライトグループを設定（ボタン）  
  `{"menu": id, "button": index, "group": 1..3}`
- `button.setAutoActivate` — 自動で決定を設定（ボタン）  
  `{"menu": id, "button": index, "on": bool}`
- `button.setLabelFormat` — ボタンのテキストの書式を設定（ボタン）  
  `{"menu": id, "button": index, "fontStyle"?: string | null, "bold"?: bool, "italic"?: bool, "underline"?: bool, "strikethrough"?: bool, "caps"?: "normal" | "all" | "small", "align"?: "left" | "center" | "right" | "justify", "tracking"?: -1000..1000, "linePitch"?: 1..1000 | null (auto, 120 % of the size), "leading"?: -100..200, "kerning"?: true (metrics) | false | -1000..1000 (1/1000 em), "baseline"?: -100..100, "verticalScale"?: 1..1000, "horizontalScale"?: 1..1000, "script"?: "normal" | "superscript" | "subscript", "antialias"?: "none" | "crisp" | "strong" | "smooth" | "sharp", "tsume"?: 0..100, "mojikumi"?: "none" | "punctuationHalf" | "lineEndHalf" | "lineEndFull" | "punctuationFull", "kinsoku"?: "none" | "weak" | "strong", "kinsokuMethod"?: "pushInFirst" | "pushOutFirst" | "pushOutOnly", "hangingPunctuation"?: bool}`
- `button.setRects` — ボタンを移動（ボタン）  
  `{"menu": id, "rects": [{"button": index, "rect": {"x": int, "y": int, "w": int, "h": int}}]}`

## 25.13 メニューのカラーセット (`menucolorset`)

- `menucolorset.save` — 新規メニューカラーセット（メニュー）  
  `{"name": string, "colorSet": a colour set (as menu.replaceColorSet takes)}`
- `menucolorset.delete` — メニューのカラーセットを削除（メニュー）  
  `{"name": string}`
- `menucolorset.export` — メニューのカラーセットを書き出し（メニュー）。取り消せない  
  `{"path": string, "colorSet": a colour set}`
- `menucolorset.read` — メニューのカラーセットを読み込み（メニュー）。取り消せない  
  `{"path": string} -> {"colorSet": a colour set}`

## 25.14 ライブラリ (`library`)

- `library.list` — ライブラリの項目（ライブラリ）。取り消せない  
  `{}`
- `library.newMenu` — ライブラリから新規メニュー（ライブラリ）  
  `{"preset"?: string, "spec"?: MenuSpec, "name"?: string, "labels"?: [string]}`
- `library.place` — ライブラリのボタンを配置（ライブラリ）  
  `{"menu": id, "preset"?: string, "button"?: ButtonSpec, "label"?: string, "x"?: n, "y"?: n (the button's centre, frame pixels: where it was dropped)}`
- `library.chapterIndex` — チャプターインデックスを作成（メニュー）  
  `{"timeline": id, "name": string, "perPage"?: count, "labels"?: [string], "previous"?: string, "next"?: string}`
- `library.setBackground` — ライブラリの背景を設定（ライブラリ）  
  `{"menu": id, "preset": string}`

## 25.15 ファーストプレイとタイトルボタン (`nav`)

- `nav.setFirstPlay` — ファーストプレイを設定（ナビゲーション）  
  `{"target": Link}`
- `nav.setFirstPlayOverride` — ディスクの上書きを設定（ディスク）  
  `{"target": Link | null}`
- `nav.setTitleRemote` — タイトルボタンを設定（ナビゲーション）  
  `{"target": Link}`

## 25.16 フローチャート (`flowchart`)

- `flowchart.moveNode` — フローチャートのノードを移動（フローチャート）  
  `{"node": item id | 0 (the disc), "x": 0..100000, "y": 0..100000}`
- `flowchart.link` — リンクを設定（フローチャート）  
  `{"command": a link command's id, "params": its params, "node": the item it links to}`
- `flowchart.arrange` — 自動レイアウト（フローチャート）  
  `{"node"?: item id | 0 (the disc); without it, every node}`

## 25.17 ディスク (`disc`)

- `disc.setName` — ディスクの名前を設定（ディスク）  
  `{"name": string}`
- `disc.setRomContent` — ROM コンテンツのフォルダーを設定（ディスク）  
  `{"path": string | null}`
- `disc.setLabel` — ディスクのラベルを設定（ディスク）  
  `{"path": string | null}`
- `disc.setDescription` — ディスクの説明を設定（ディスク）  
  `{"description": string}`
- `disc.setUserOps` — ディスクのユーザー操作を設定（ディスク）  
  `{"prohibited": ["fastForward", ...]}`
- `disc.setAudio` — ディスクのオーディオを設定（ディスク）  
  `{"track": 1..8 | null}`
- `disc.setAudioLanguage` — ディスクのオーディオの言語を設定（ディスク）  
  `{"language": "ja" | null}`
- `disc.setLayerBreak` — レイヤーブレークを設定（ディスク）  
  `{"timeline": id, "time": ticks | "timecode": "00;45;12;15"} | {"timeline": null} (automatic)`
- `disc.setSubtitle` — ディスクの字幕を設定（ディスク）  
  `{"track": 1..32 | "off" | null}`
- `disc.setKind` — ディスクの種類を設定（ディスク）  
  `{"kind": "dvd"|"bluRay"}`
- `disc.setStandard` — テレビ方式を設定（ディスク）  
  `{"standard": "ntsc"|"pal"}`
- `disc.setAspect` — 縦横比を設定（ディスク）  
  `{"aspect": "4:3"|"16:9"}`
- `disc.setBlurayVideo` — Blu-ray のビデオを設定（ディスク）  
  `{"video": "sd"|"1080p23.976"|"1080p24"|"1080i59.94"|"1080i50"|"1440p23.976"|"1440p24"|"1440i59.94"|"1440i50"|"720p59.94"|"720p50"|"720p23.976"|"720p24"}`
- `disc.matchSourceFrameRate` — 素材と同じフレームレート（ディスク）  
  `{"asset": id (a video asset)}`
- `disc.setBlurayCodec` — Blu-ray のコーデックを設定（ディスク）  
  `{"codec": "auto"|"h264"|"mpeg2"}`
- `disc.setBlurayRejectAudioTail` — Blu-ray の音声を途中で切らない（ディスク）  
  `{"on": bool}`
- `disc.setBlurayRequireFlacLpcm` — FLAC は LPCM のみ許可（ディスク）  
  `{"on": bool}`
- `disc.setBluraySourceVideoOnly` — トランスコードを選ばない限り Blu-ray の元の映像を維持（ディスク）  
  `{"on": bool}`
- `disc.setCapacity` — 容量を設定（ディスク）  
  `{"capacity": "dvd5"|"dvd9"|"bd25"|"bd50"|"bd100"|"bd128"|{"custom":{"bytes":n}}}`
- `disc.setParentalLevel` — ペアレンタルレベルを設定（ディスク）  
  `{"level": 0..8}`
- `disc.setRegions` — リージョンを設定（ディスク）  
  `{"regions": [1..8]}`
- `disc.setMenuOptions` — メニューの環境設定を変更（編集 ▸ 環境設定）  
  `{"vertical"?: bool, "verticalWrap"?: bool, "verticalWrapMode"?: "same" | "next", "horizontal"?: bool, "horizontalWrap"?: bool, "horizontalWrapMode"?: "same" | "next", "excludeNextPrevious"?: bool, "syncButtonNames"?: bool, "nameButtonsFromLinks"?: bool}`
- `disc.usage` — ディスクの使用量を見積もる（ディスク）。取り消せない  
  `{}`

## 25.18 Blu-ray のディスク (`bluray`)

- `bluray.playlists` — Blu-ray のプレイリスト（ファイル ▸ 読み込み）。取り消せない  
  `{"path": string (a drive, a disc folder, BDMV, .mpls)} → {"folder", "title", "main", "playlists": [{"playlist", "seconds", "chapters", "clips", "audio", "subtitles", "missing"?, "hevc"?, "error"?}]}`

## 25.19 FilmCraft (`filmcraft`)

- `filmcraft.sequences` — FilmCraft プロジェクトのシーケンス（タイムライン）。取り消せない  
  `{"path": string (.fcproj)}`

## 25.20 プロジェクトプレビュー (`preview`)

- `preview.open` — プレビューを開く（プレビュー）。取り消せない  
  `{"path"?: "a built disc: its VIDEO_TS folder, the folder holding BDMV, a disc image (.iso) or a DDP image's folder, read in place (without it, from the project without building)", "menu"?: the VMGM's PGCN, "button"?: n (with menu, the button selected; from 1), "title"?: n, "chapter"?: n, "parentalLevel"?: 1..8 (the player's parental level; a built Blu-ray reads it as an age in PSR13), "audioLanguage"?: "en" and so on (a built Blu-ray: the player's audio language), "subtitleLanguage"?: the same for subtitles, "country"?: "JP" and so on (the player's country, ISO 3166, which picks a DVD parental block's version; default US)}`
- `preview.key` — リモコンのキー（プレビュー）。取り消せない  
  `{"key": "up"|"down"|"left"|"right"|"enter"|"finish"|"menu"|"title"|"next"|"previous"|"1" to "9" (the menu's button of that number, pressed)}`
- `preview.chapter` — チャプターへ移動（プレビュー）。取り消せない  
  `{"chapter": n}`
- `preview.streams` — オーディオと字幕を選択（プレビュー）。取り消せない  
  `{"audio"?: 1..8, "subtitle"?: 1..32 | "off"}`
- `preview.state` — プレビューの状態（プレビュー）。取り消せない  
  `{}`
- `preview.close` — プレビューを閉じる（プレビュー）。取り消せない  
  `{}`

## 25.21 ビルド (`build`)

- `build.start` — ビルド（ファイル）。取り消せない  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "audioLanguage"?: "ja"}`
- `build.transcode` — 今すぐトランスコード（ファイル ▸ トランスコード）。取り消せない  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "asset"?: id (only the timelines that use that asset; without it, the whole project)}`
- `build.revert` — オリジナルに戻す（ファイル ▸ トランスコード）。取り消せない  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "asset": id} → {"removed": the number of files removed}`
