# 25. Command Reference

[Contents](README.md) · Previous: [24. Glossary](24-glossary.md#24-glossary) · Next: [26. Screen Reference](26-screen-reference.md#26-screen-reference)

> **In this chapter**
>
> - Look up every DiscCraft command and its parameters

Everything DiscCraft does is an engine command, and the same can be done from the window, from the command line
(`disccraft-cli exec` / `run`, [chapter 20](20-command-line.md#20-command-line-and-scripts)) and through MCP
([chapter 21](21-mcp.md#21-using-disccraft-from-ai-agents-mcp)). This chapter is the list `disccraft-cli commands`
prints, made from DiscCraft's commands.

> **Details**
>
> - Each line is a command's id, its name (the name the undo history shows) and its parameters (JSON)
> - The `?` of `"name"?:` marks one that can be left out; an `id` is the number of a project item (a command's
>   result or `project.inspect` tells it)
> - A command marked "not undoable" does not go into the undo history (writing files, building, the preview and so on)

## 25.1 Projects (`file`)

- `file.new` — New Project (File); Ctrl+N (Mac: ⌘N); not undoable  
  `{"kind"?: "dvd"|"bluRay", "standard"?: "ntsc"|"pal", "discardChanges"?: bool (in the open window: lose its unsaved changes)}`
- `file.open` — Open Project (File); Ctrl+O (Mac: ⌘O); not undoable  
  `{"path": string, "discardChanges"?: bool (in the open window: lose its unsaved changes)}`
- `file.save` — Save (File); Ctrl+S (Mac: ⌘S); not undoable  
  `{"path"?: string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}`
- `file.saveAs` — Save As (File); Ctrl+Shift+S (Mac: ⇧⌘S); not undoable  
  `{"path": string} → {"path", "leftBehind"?: [string] (files of the project that could not be put beside it and are still in the temporary folder)}`

## 25.2 The Project panel and checking (`project`)

- `project.remove` — Delete Item (Project)  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow"|"playlist", "id": id}`
- `project.duplicate` — Duplicate Item (Project)  
  `{"kind": "timeline"|"menu"|"slideshow"|"playlist"|"chapterPlaylist", "id": id} → {"kind", "id"} (the copy)`
- `project.rename` — Rename (Project)  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow"|"playlist", "id": id, "name": string}`
- `project.setDescription` — Set Description (Project)  
  `{"kind": "asset"|"timeline"|"menu"|"slideshow", "id": id, "description": string}`
- `project.createFolder` — Create Folder (Project)  
  `{"name"?: string, "parent"?: folder id}`
- `project.renameFolder` — Rename Folder (Project)  
  `{"folder": id, "name": string}`
- `project.removeFolder` — Delete Folder (Project)  
  `{"folder": id}`
- `project.moveToFolder` — Move to Folder (Project)  
  `{"id": item or folder id, "folder": folder id | null}`
- `project.check` — Check Project (Project); not undoable  
  `{}`
- `project.inspect` — Inspect Project (Project); not undoable  
  `{}`

## 25.3 Undo and redo (`edit`)

- `edit.undo` — Undo (Edit); Ctrl+Z (Mac: ⌘Z); not undoable  
  `{"steps"?: 1..100}`
- `edit.redo` — Redo (Edit); Ctrl+Shift+Z (Mac: ⇧⌘Z); not undoable  
  `{"steps"?: 1..100}`

## 25.4 Assets (`asset`)

- `asset.import` — Import Asset (Assets)  
  `{"path": string}`
- `asset.setPath` — Replace Asset File (Assets)  
  `{"asset": id, "path": "file", "others": bool (also finds the project's other missing files, where they stood beside the old one)}`
- `asset.list` — List Assets (Assets); not undoable  
  `{}`
- `asset.getMetadata` — Asset Metadata (Assets); not undoable  
  `{"asset": id}`
- `asset.setMetadata` — Write Asset Metadata (Assets); not undoable  
  `{"asset": id, "fields": {"dc:title"?: string, "dc:creator"?: "name; name", "xmp:Rating"?: "-1".."5", "xmpRights:Marked"?: "True" | "False", …: the properties the Metadata panel edits (prefix:name); an empty string removes one}}`
- `asset.compositions` — EffectCraft Project Compositions (Assets); not undoable  
  `{"asset": id}`
- `asset.setComposition` — Choose Asset Composition (Assets)  
  `{"asset": id, "composition": string | null}`
- `asset.locateTranscoded` — Locate Transcoded File (File ▸ Locate Transcoded File)  
  `{"asset": id, "disc": "dvd" | "bluray", "video": string | null (null: forget), "audio"?: string}`
- `asset.setTranscode` — Transcode Settings (Assets)  
  `{"asset": id, "kbps": number | null (null: automatic), "mode"?: "vbr" | "vbr2Pass" | "cbr" (VBR 1 pass / VBR 2 pass / CBR), "audio"?: "dolbyDigital" | "pcm" (the DVD's sound), "preset"?: string | null (the name of the DVD quality preset chosen), "film"?: bool (23.976 film shown by 3:2 pulldown, for an NTSC DVD; with its own rate only), "quality"?: 1-5 (how hard the encoder looks for movement: 5 for high quality, 2 for low; with its own rate only; left out: unchanged, 5 when automatic)}`
- `asset.setBlurayTranscode` — Transcode Settings (Blu-ray) (Assets)  
  `{"asset": id, "kbps": number | null (null: automatic), "maxKbps"?: number (the peak; left out: kbps), "preset"?: string (the name of a quality preset), "video"?: "1080p23.976" | "1080p24" | "1080i59.94" | "1080i50" | "1440p23.976" | "1440p24" | "1440i59.94" | "1440i50" | "720p59.94" | "720p50" | "720p23.976" | "720p24" | null (the format of this video's title on an HD Blu-ray; null: the project settings, codec included; left out: unchanged), "codec"?: "h264" | "mpeg2" | null (the codec of this video's title on an HD Blu-ray; null: the project's; left out: unchanged), "quality"?: 1-5 (MPEG-2 quality; 3 for long-form presets; left out: 5), "mode"?: "vbr" | "vbr2Pass" | "cbr" (how the rate is kept; left out: vbr)}`
- `asset.fitsBluray` — Fits the Blu-ray Format As It Is (Assets); not undoable  
  `{"asset": id, "video": "sd" | "1080p23.976" | "1080p24" | "1080i59.94" | "1080i50" | "1440p23.976" | "1440p24" | "1440i59.94" | "1440i50" | "720p59.94" | "720p50" | "720p23.976" | "720p24"} → {"fits": bool (whether this video goes into a title of that format without transcoding)}`
- `asset.setRendering` — Rendering Settings (Maximum Render Quality, Frame Blending) (Assets)  
  `{"asset": id, "maxRenderQuality"?: bool (Use Maximum Render Quality: scaling with a Lanczos filter, stretched by the scale when scaling down), "frameBlend"?: bool (Use Frame Blending: a picture that falls between two frames of the source mixes them by nearness)} (what is left out stays as it is)`
- `asset.setIgnoreAlpha` — Interpret Footage (Ignore Alpha Channel) (Assets)  
  `{"asset": id, "ignore": bool}`
- `asset.setPixelAspect` — Interpret Footage (Assets)  
  `{"asset": id, "aspect": [width, height] | null (null: the file's pixel aspect ratio)}`
- `asset.pixelAspect` — Pixel Aspect Ratio (Assets); not undoable  
  `{"asset": id}`
- `asset.pending` — Check Assets Being Read (Assets); not undoable  
  `{}`
- `asset.probe` — Probe Asset Duration (Assets); not undoable  
  `{"asset": id, "wait": bool (default true; false: when not open yet, opens it in the background and returns {"pending": true})}`
- `asset.thumbnail` — Make Asset Thumbnail (Assets); not undoable  
  `{"asset": id, "edge"?: 16..=1920 (the longer side at most; default 128)}`
- `asset.saveFrame` — Save Frame as File (Assets); not undoable  
  `{"asset": id, "seconds": f64, "path": "….png"}`
- `asset.frame` — Get Asset Frame (Assets); not undoable  
  `{"asset": id, "seconds": f64, "bright"?: bool, "poster"?: bool, "bars"?: bool, "width"?: n, "height"?: n (the frame to fit it in, with bands), "wait"?: bool (default true; false: when not open yet, opens it in the background and returns {"pending": true})}`
- `asset.transcodeStatus` — Asset Transcode Status (Assets); not undoable  
  `{"output"?: "folder" | "iso" | "ddp", "path"?: string}`

## 25.5 Timelines (`timeline`)

- `timeline.import` — Import as Timeline (File ▸ Import)  
  `{"paths": [string]} → {"assets": [id], "timelines": [id], "soundLeftOut"?, "soundAsItIs"?, "subtitlesLeftOut"? (as timeline.create gives)}`
- `timeline.create` — Create Timeline (Timeline)  
  `{"asset"?: id (left out: an empty timeline), "name"?: string} → {"timeline", "soundLeftOut"?: [string] (sound of the video that no disc takes and DiscCraft cannot decode, such as Dolby TrueHD: it has no track), "soundAsItIs"?: [string] (DTS: its track goes on the disc as it is and is not heard before), "subtitlesLeftOut"?: [{"format", "language", "why"}] (subtitle tracks of the video that the timeline did not get: "format" for one that is not read, such as DVB or ARIB, "nothing" for an empty or damaged one, "full" past 32)}`
- `timeline.addChapter` — Add Chapter (Timeline); C  
  `{"timeline": id, "timecode"?: "HH:MM:SS;FF", "time"?: ticks, "name"?: string}`
- `timeline.appendVideo` — Add Video Clip (Timeline)  
  `{"timeline": id, "asset": id} → {"clip", "chapter", "audioTrack": number or null, "time", "timecode", "soundLeftOut"?, "soundAsItIs"?, "subtitlesLeftOut"? (as timeline.create gives), "soundNotJoined"?: true (its sound or that of the clips before is DTS, and the other is not)}`
- `timeline.removeVideo` — Delete Video Clip (Timeline)  
  `{"timeline": id, "clip": index (1 = the second clip), "ripple"?: bool (false: its place is left empty)}`
- `timeline.trimVideo` — Trim Video Clip (Timeline)  
  `{"timeline": id, "clip": index, "edge": "in" | "out", "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.moveVideo` — Move Video Clip (Timeline)  
  `{"timeline": id, "clip": index, "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.clips` — List Video Clips; not undoable  
  `{"timeline": id}`
- `timeline.removeChapter` — Delete Chapter (Timeline)  
  `{"timeline": id, "chapter": index}`
- `timeline.moveChapter` — Move Chapter (Timeline)  
  `{"timeline": id, "chapter": index, "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.renameChapter` — Rename Chapter (Timeline)  
  `{"timeline": id, "chapter": index, "name": string}`
- `timeline.setPosterFrame` — Set Poster Frame (Timeline)  
  `{"timeline": id, "chapter": index, "time"?: ticks | null, "timecode"?: string}`
- `timeline.setEndAction` — Set End Action (Timeline)  
  `{"timeline": id, "target": Link}`
- `timeline.setParentalLevel` — Set Parental Level (Timeline)  
  `{"timeline": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `timeline.setParentalAlternative` — Set If Not Allowed (Timeline)  
  `{"timeline": id, "target": Link (not set: stop)}`
- `timeline.setParentalChapter` — Set Chapter Parental Alternative (Timeline)  
  `{"timeline": id, "chapter": from 0 (the chapter's number - 1), "level": 2-8 (players below this level play the alternative) | null (no alternative), "asset"?: id (the alternative video; needed with level)}`
- `timeline.setMenuRemote` — Set Remote Menu (Timeline)  
  `{"timeline": id, "target": Link}`
- `timeline.setPopupMenu` — Set Pop-up Menu (Timeline)  
  `{"timeline": id, "menu": id | null}`
- `timeline.list` — List Timelines (Timeline); not undoable  
  `{}`
- `timeline.addAudioTrack` — Add Audio Track (Timeline)  
  `{"timeline": id, "asset": id, "language"?: string, "stream"?: number (the file's sound stream, 0 = its first)}`
- `timeline.addSubtitleTrack` — Add Subtitle Track (Timeline)  
  `{"timeline": id, "asset": id (.srt), "language"?: string, "stream"?: number (a VobSub's language, 0 = the file's first; without it every language of the file becomes a track)} → {"track", "tracks"}`
- `timeline.importSourceChapters` — Source Chapters to Chapter Points (Timeline)  
  `{"timeline": id, "replace"?: bool (replaces the chapter points there are)} → {"added", "skipped"} (the chapters in an mkv or mp4)`
- `timeline.importSourceSubtitles` — Subtitles in the Video to Subtitle Tracks (Timeline)  
  `{"timeline": id} → {"added", "extended", "there", "skipped", "subtitlesLeftOut"? (as timeline.create gives)} (the subtitles in the files of all the clips: an mkv's, and an mp4 / mov's text and VobSub tracks, are taken out to .srt / .sup / .idx in '<project>.subtitles' and added as subtitle tracks, one for each language; a track that has some of them from before is extended, and one that has them all is left as it is (there); a DVD draws PGS in its four colours, a Blu-ray makes VobSub PGS)`
- `timeline.importFilmCraftMarkers` — FilmCraft Markers to Chapters (Timeline)  
  `{"timeline": id, "path": string (.fcproj), "sequence"?: string, "all"?: bool}`
- `timeline.setSubtitleColors` — Set Timeline Color Set (Timeline)  
  `{"timeline": id, "groups": [{"fill": [r, g, b], "fillOpacity"?: 0-100, "stroke": [r, g, b], "strokeOpacity"?: 0-100, "antialias"?: [r, g, b], "antialiasOpacity"?: 0-100} x 3] | null}`
- `timeline.setSubtitleGroup` — Set Subtitle Track Color Group (Timeline)  
  `{"timeline": id, "track": index, "group": 1-3}`
- `timeline.removeSubtitleTrack` — Delete Subtitle Track (Timeline)  
  `{"timeline": id, "track": index}`
- `timeline.setAspect` — Set Timeline Aspect Ratio (Timeline)  
  `{"timeline": id, "aspect": "4:3" | "16:9" | null (the disc's)}`
- `timeline.setOverride` — Set Override (Timeline)  
  `{"timeline": id, "target": Link | null}`
- `timeline.setUserOps` — Set User Operations (Timeline)  
  `{"timeline": id, "prohibited": ["fastForward", ...]}`
- `timeline.trimAudio` — Trim Audio Clip (Timeline)  
  `{"timeline": id, "track": index, "clip"?: number (0 = the first clip), "edge": "in" | "out", "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.moveAudio` — Move Audio Clip (Timeline)  
  `{"timeline": id, "track": index, "clip"?: number (0 = the first clip), "timecode"?: "HH:MM:SS;FF", "time"?: ticks}`
- `timeline.setAudioStream` — Set Audio Track Stream (Timeline)  
  `{"timeline": id, "track": index, "stream": number (the file's sound stream, 0 = its first)}`
- `timeline.setTrackLanguage` — Set Track Language (Timeline)  
  `{"timeline": id, "kind": "audio"|"subtitle", "track": index, "language": "ja" (ISO 639-1, or "")}`
- `timeline.addAudioClip` — Add Audio Clip (Timeline)  
  `{"timeline": id, "track": index, "asset": id, "timecode"?: "HH:MM:SS;FF", "time"?: ticks (left out: after the last clip)}`
- `timeline.removeAudioClip` — Delete Audio Clip (Timeline)  
  `{"timeline": id, "track": index, "clip": number (0 = the first clip)}`
- `timeline.removeAudioTrack` — Delete Audio Track (Timeline)  
  `{"timeline": id, "track": index}`
- `timeline.importBluray` — Import from Blu-ray (File ▸ Import)  
  `{"path": string, "playlist"?: number (default: the longest), "name"?: string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"timeline", "playlist", "clips", "chapters", "audioTracks", "audioLeftOut": [string], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job], "assets": [id], "existing": bool (a timeline of the same clips was there already)}`
- `timeline.addBluraySubtitle` — Blu-ray Subtitles to Subtitle Tracks (Timeline)  
  `{"job": job (one of subtitleJobs, after it is taken out)} → {"asset", "track", "kind": "subtitle" | "audio"}`

## 25.6 Subtitles (`subtitle`)

- `subtitle.cues` — List Subtitles (Timeline); not undoable  
  `{"asset": id, "timeline"?: id, "track"?: index (the times on that timeline, whose clips may have been trimmed or moved; left out: the file's own)}`
- `subtitle.addCue` — Add Subtitle (Timeline)  
  `{"asset": id, "start": ticks, "end"?: ticks, "text"?: string, "timeline"?: id, "track"?: index (the times are those on that timeline; left out: the file's own)}`
- `subtitle.setCue` — Change Subtitle (Timeline)  
  `{"asset": id, "cue": index, "start"?: ticks, "end"?: ticks, "text"?: string, "group"?: 1-3 | null, "stroke"?: "none" | "thin" | "medium" | "thick" | "extraThick" | null, "align"?: 0-100 | null, "justify"?: "left" | "center" | "right" | null, "timeline"?: id, "track"?: index (the times are those on that timeline; left out: the file's own)}`
- `subtitle.removeCue` — Delete Subtitle (Timeline)  
  `{"asset": id, "cue": index}`
- `subtitle.readImageScript` — Read Image Script (Timeline); not undoable  
  `{"path": string, "fab"?: bool (a FAB image script), "folder"?: string (a FAB script's pictures; default: the script's folder)}`
- `subtitle.importImageScript` — Import Subtitles (Image Script) (Timeline)  
  `{"path": string, "fab"?: bool, "folder"?: string, "background"?: "#rrggbb", "fill"?: "#rrggbb", "outline"?: "#rrggbb" (default: guessed from the first picture), "offset"?: ticks (Relative: added to every timecode)}`
- `subtitle.exportSrt` — Export Subtitles (Timeline); not undoable  
  `{"asset": id, "path": string (.txt: Encore's text script, otherwise SRT), "timeline"?: id, "track"?: index (the subtitles as that timeline shows them; left out: as the file has them)}`

## 25.7 Subtitle color sets (`colorset`)

- `colorset.save` — Save Subtitle Color Set As (Timeline)  
  `{"name": string, "timeline"?: id, "slideshow"?: id}`
- `colorset.apply` — Apply Subtitle Color Set (Timeline)  
  `{"name": string, "timeline"?: id, "slideshow"?: id}`
- `colorset.delete` — Delete Subtitle Color Set (Timeline)  
  `{"name": string}`
- `colorset.export` — Export Subtitle Color Set (Timeline); not undoable  
  `{"timeline"?: id, "slideshow"?: id, "path": string}`
- `colorset.import` — Import Subtitle Color Set (Timeline)  
  `{"timeline"?: id, "slideshow"?: id, "path": string}`

## 25.8 Slideshows (`slideshow`)

- `slideshow.import` — Import as Slideshow (File ▸ Import)  
  `{"paths": [string]}`
- `slideshow.create` — Create Slideshow (Slideshow)  
  `{"name"?: string, "slideSeconds"?: number}`
- `slideshow.addSlide` — Add Slide (Slideshow)  
  `{"slideshow": id, "asset": id, "seconds"?: number}`
- `slideshow.setSlideDuration` — Set Slide Duration (Slideshow)  
  `{"slideshow": id, "slide": index, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setSlideScale` — Set Slide Scale (Slideshow)  
  `{"slideshow": id, "slide": index, "scale": "scaleAndMatte" | "scaleAndCrop" | "noScale"}`
- `slideshow.setSlideSubtitle` — Create Slide Subtitle (Slideshow)  
  `{"slideshow": id, "slide": index, "on"?: bool, "name"?: bool, "description"?: bool, "stroke"?: "none" | "thin" | "medium" | "thick" | "extraThick", "align"?: 0-100, "group"?: 1-3}`
- `slideshow.setSlideText` — Set Slide Name and Description (Slideshow)  
  `{"slideshow": id, "slide": index, "name"?: string, "description"?: string}`
- `slideshow.setSlideTransition` — Set Slide Transition (Slideshow)  
  `{"slideshow": id, "slide": index, "kind": "none" | "crossDissolve" | "dipToBlack" | "wipe" | null, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setTransition` — Set Slideshow Transition (Slideshow)  
  `{"slideshow": id, "kind"?: "none" | "crossDissolve" | "dipToBlack" | "wipe", "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.setSubtitleColors` — Set Slideshow Subtitle Color Set (Slideshow)  
  `{"slideshow": id, "groups": [{"fill": [r, g, b], "fillOpacity"?: 0-100, "stroke": [r, g, b], "strokeOpacity"?: 0-100, "antialias"?: [r, g, b], "antialiasOpacity"?: 0-100} x 3] | null}`
- `slideshow.setSlideEffect` — Set Slide Pan and Zoom (Slideshow)  
  `{"slideshow": id, "slide": index, "on"?: bool, "pan"?: "none" | "left" | "right" | "up" | "down", "zoom"?: "in" | "out" | "none"}`
- `slideshow.setRandomPanZoom` — Set Slideshow Random Pan and Zoom (Slideshow)  
  `{"slideshow": id, "on": bool}`
- `slideshow.setManualAdvance` — Set Slideshow Manual Advance (Slideshow)  
  `{"slideshow": id, "manual": bool, "slide"?: index (that slide only; without it, the whole slideshow)}`
- `slideshow.setDefaultDuration` — Set Slideshow Slide Duration (Slideshow)  
  `{"slideshow": id, "seconds"?: number, "timecode"?: string, "time"?: ticks}`
- `slideshow.removeSlide` — Delete Slide (Slideshow)  
  `{"slideshow": id, "slide": index}`
- `slideshow.setAudio` — Set Audio (Slideshow)  
  `{"slideshow": id, "asset"?: id | null}`
- `slideshow.addAudioClip` — Add Slideshow Audio (Slideshow)  
  `{"slideshow": id, "asset": id}`
- `slideshow.removeAudioClip` — Delete Slideshow Audio (Slideshow)  
  `{"slideshow": id, "index": n}`
- `slideshow.setAudioOptions` — Slideshow Audio Settings (Slideshow)  
  `{"slideshow": id, "loop"?: bool, "fit"?: bool}`
- `slideshow.setParentalLevel` — Set Parental Level (Slideshow)  
  `{"slideshow": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `slideshow.setEndAction` — Set End Action (Slideshow)  
  `{"slideshow": id, "target": Link}`
- `slideshow.setOverride` — Set Override (Slideshow)  
  `{"slideshow": id, "target"?: Link} (where to go when the title the end action plays is over)`
- `slideshow.setMenuRemote` — Set Remote Menu (Slideshow)  
  `{"slideshow": id, "target": Link} (DVD; "lastMenu" unless it is set)`
- `slideshow.setUserOps` — Set User Operations (Slideshow)  
  `{"slideshow": id, "prohibited": [op]}`
- `slideshow.list` — List Slideshows (Slideshow); not undoable  
  `{}`

## 25.9 Playlists (`playlist`)

- `playlist.create` — Create Playlist (Playlist)  
  `{"name"?: string, "items"?: [id]}`
- `playlist.addItem` — Add Item (Playlist)  
  `{"playlist": id, "timeline"?: id, "slideshow"?: id, "chapterPlaylist"?: id, "target"?: Link, "at"?: index}`
- `playlist.moveItem` — Move Item (Playlist)  
  `{"playlist": id, "from": index, "to": index}`
- `playlist.removeItem` — Delete Item (Playlist)  
  `{"playlist": id, "item": index}`
- `playlist.setEndAction` — Set End Action (Playlist)  
  `{"playlist": id, "target": Link}`
- `playlist.list` — List Playlists (Playlist); not undoable  
  `{}`

## 25.10 Chapter playlists (`chapterplaylist`)

- `chapterplaylist.create` — Create Chapter Playlist (Chapter Playlist)  
  `{"timeline": id, "name"?: string, "chapters"?: [index]}`
- `chapterplaylist.addChapter` — Add Chapter (Chapter Playlist)  
  `{"chapterPlaylist": id, "chapter": index | "chapters": [index, ...], "at"?: index} → {"entry", "entries"} (chapters: in one step, in this order)`
- `chapterplaylist.removeEntry` — Delete Entry (Chapter Playlist)  
  `{"chapterPlaylist": id, "entry": index}`
- `chapterplaylist.moveEntry` — Move Entry (Chapter Playlist)  
  `{"chapterPlaylist": id, "from": index, "to": index}`
- `chapterplaylist.setParentalLevel` — Set Parental Level (Chapter Playlist)  
  `{"chapterPlaylist": id, "level": null (the disc's level) | 0 (none) | 1-8}`
- `chapterplaylist.setEndAction` — Set End Action (Chapter Playlist)  
  `{"chapterPlaylist": id, "target": Link}`
- `chapterplaylist.setOverride` — Set Override (Chapter Playlist)  
  `{"chapterPlaylist": id, "target"?: Link}`
- `chapterplaylist.setOrder` — Set Playback Type (Chapter Playlist)  
  `{"chapterPlaylist": id, "order": "sequential" | "random" | "shuffle"}`
- `chapterplaylist.setUserOps` — Set User Operations (Chapter Playlist)  
  `{"chapterPlaylist": id, "prohibited": [op]}`
- `chapterplaylist.list` — List Chapter Playlists (Chapter Playlist); not undoable  
  `{}`

## 25.11 Menus (`menu`)

- `menu.importBluray` — Import Blu-ray Menu (File ▸ Import)  
  `{"path": string, "subtitlesLater"?: bool (true: the subtitles, the DTS sound and the Dolby Digital of Dolby TrueHD sound are not taken out but returned as subtitleJobs)} → {"menu", "buttons", "timelines": [id], "leftOut": [string], "assets": [id], "subtitleTracks", "subtitlesLeftOut": [string], "subtitleJobs": [job]}`
- `menu.setAspect` — Set Menu Aspect Ratio (Menu)  
  `{"menu": id, "aspect": "4:3" | "16:9"}`
- `menu.setRichHighlights` — Change Rich Color Highlights (Menu)  
  `{"menu": id, "on": bool}`
- `menu.addPage` — Add New Page (Menu)  
  `{"menu": id}`
- `menu.replace` — Replace Menu (Menu)  
  `{"menu": id, "path"?: "menu.psd", "preset"?: string, "spec"?: MenuSpec}`
- `menu.import` — Import as Menu (File ▸ Import)  
  `{"path": "menu.psd", "popup"?: bool, "pageOf"?: id}`
- `menu.fillChapterIndex` — Create Chapter Index (Menu)  
  `{"menu": id}`
- `menu.fillChapterIndexPages` — Create Multi-Page Chapter Index (Menu)  
  `{"menu": id}`
- `menu.applyPsd` — Apply PSD to Menu (Menu)  
  `{"menu": id, "path": "menu.psd"}`
- `menu.applyMotion` — Apply Motion to Menu (Menu)  
  `{"menu": id, "path": "menu.mp4"}`
- `menu.setUserOps` — Set Menu User Operations (Menu)  
  `{"menu": id, "prohibited": ["buttonSelect", ...]}`
- `menu.create` — Create Menu (Menu)  
  `{"name"?: string}`
- `menu.setBackground` — Set Background (Menu)  
  `{"menu": id, "color"?: "#RRGGBB", "asset"?: id, "video"?: id, "seconds"?: 1..30} (a menu made from a PSD keeps it over the video)`
- `menu.setColors` — Set Colors (Menu)  
  `{"menu": id, "text"?: "#RRGGBB", "highlight"?: "#RRGGBB"}`
- `menu.addButton` — Add Button (Menu)  
  `{"menu": id, "label": string, "target"?: Link, "rect"?: {"x": int, "y": int, "w": int, "h": int}}`
- `menu.removeButton` — Delete Button (Menu)  
  `{"menu": id, "button": index}`
- `menu.setDefaultButton` — Set Default Button (Menu)  
  `{"menu": id, "button": index}`
- `menu.setOverride` — Set Menu Override (Menu)  
  `{"menu": id, "target": Link | null}`
- `menu.setPopup` — Set as Blu-ray Pop-up Menu (Menu)  
  `{"menu": id, "on": bool}`
- `menu.setPopupBackground` — Set Pop-up Background (Menu)  
  `{"menu": id, "timeline": id | null, "timecode"?: "00;00;10;00"}`
- `menu.setLoops` — Set Loop Count (Menu)  
  `{"menu": id, "loops": "once" | "forever" | 2..9999 | null}`
- `menu.setAnimateButtons` — Change Motion Buttons (Menu)  
  `{"menu": id, "on": bool}`
- `menu.setLoopPoint` — Set Loop Point (Menu)  
  `{"menu": id, "timecode": "00;00;02;00" | null}`
- `menu.setAudio` — Set Menu Audio (Menu)  
  `{"menu": id, "asset": id | null}`
- `menu.setEndAction` — Set Menu End Action (Menu)  
  `{"menu": id, "target": Link}`
- `menu.setDuration` — Set Menu Duration (Menu)  
  `{"menu": id, "seconds": 1..254 | null}`
- `menu.setColorSet` — Set Menu Color Set (Menu)  
  `{"menu": id, "group": 1..3, "selected"?: "#RRGGBB", "activated"?: "#RRGGBB"}`
- `menu.setButtonOffset` — Set Button Number Offset (Menu)  
  `{"menu": id, "offset": 0..35}`
- `menu.setAutoRoute` — Route Buttons Automatically (Menu)  
  `{"menu": id, "on": bool}`
- `menu.list` — List Menus (Menu); not undoable  
  `{}`
- `menu.replaceColorSet` — Replace Menu Color Set (Menu)  
  `{"menu": id, "colorSet": {"groups": [{"selected": [r, g, b], "activated": [r, g, b], "selectedOpacity"?: 0..100, "activatedOpacity"?: 0..100, "sameActivated"?: bool, "more"?: [{"selected": [r, g, b], "selectedOpacity"?: 0..100, "activated": [r, g, b], "activatedOpacity"?: 0..100} x 2]} x 3], "normal"?: {"color": [r, g, b], "opacity": 0..100}, "normalMore"?: [{"color": [r, g, b], "opacity": 0..100} x 2]} | null}`
- `menu.addText` — Add Text (Menu)  
  `{"menu": id, "text": string, "x": n, "y": n, "size"?: 8..200, "color"?: "#RRGGBB", "vertical"?: bool (vertical text), "boxWidth"?: 16..4096 (paragraph text's width), "font"?: string | null, "fontStyle"?: string | null, and the character settings of menu.setText (bold, align, tracking, …)}`
- `menu.placeText` — Place Text (Menu)  
  `{"menu": id, "text": MenuText (a text object as a project keeps it: a Library text item), "x"?: n, "y"?: n (its top left corner; else its own)}`
- `menu.setText` — Change Text (Menu)  
  `{"menu": id, "index": n, "text"?: string, "x"?: n, "y"?: n, "size"?: 8..200, "color"?: "#RRGGBB" | null, "font"?: string | null, "fontStyle"?: string | null, "bold"?: bool, "italic"?: bool, "underline"?: bool, "strikethrough"?: bool, "caps"?: "normal" | "all" | "small", "align"?: "left" | "center" | "right" | "justify", "tracking"?: -1000..1000, "linePitch"?: 1..1000 | null (auto, 120 % of the size), "leading"?: -100..200, "kerning"?: true (metrics) | false | -1000..1000 (1/1000 em), "baseline"?: -100..100, "verticalScale"?: 1..1000, "horizontalScale"?: 1..1000, "script"?: "normal" | "superscript" | "subscript", "antialias"?: "none" | "crisp" | "strong" | "smooth" | "sharp", "tsume"?: 0..100, "mojikumi"?: "none" | "punctuationHalf" | "lineEndHalf" | "lineEndFull" | "punctuationFull", "kinsoku"?: "none" | "weak" | "strong", "kinsokuMethod"?: "pushInFirst" | "pushOutFirst" | "pushOutOnly", "hangingPunctuation"?: bool, "vertical"?: bool, "boxWidth"?: 16..4096 | null, "boxHeight"?: 16..4096 | null (a paragraph text's height: the lines past it are not drawn), "from"?: n, "to"?: n (characters from..to of the text, counted in characters: size, color, font, fontStyle, bold, italic, underline, strikethrough, caps, tracking and baseline are set for them alone, null going back to the text's; the other fields for the whole text. Without them those fields are set for every character)}`
- `menu.setLabelFont` — Set Button Text Font (Menu)  
  `{"menu": id, "font": string | null}`
- `menu.removeText` — Delete Text (Menu)  
  `{"menu": id, "index": n}`
- `menu.threadText` — Thread Text (Menu)  
  `{"menu": id, "index": n (a horizontal paragraph text, or the last frame of a threaded text), "to"?: n (a paragraph text of its own: its text goes on at the end, on a line of its own; else a new frame of the same size), "x"?: n, "y"?: n (the new frame's top left corner; else to the right of the frame, or under it)}`
- `menu.unthreadText` — Remove Text Threading (Menu)  
  `{"menu": id, "index": n (any frame of the threaded text)} → {"removed": [n] (the empty frames that went, by their index before)}`
- `menu.setShadow` — Set Drop Shadow (Object)  
  `{"menu": id, "text" | "button" | "graphic": index, "shadow": {"color"?: "#RRGGBB", "opacity"?: 0..100, "angle"?: 0..359, "distance"?: 0..100, "size"?: 0..100, "spread"?: 0..100} | null}`
- `menu.applyStyle` — Apply Style (Object)  
  `{"menu": id, "text" | "button" | "graphic": index, "style": {"size"?, "color"?, "font"?, "fontStyle"?, "bold"?, … (the character settings of menu.setText), "shadow"?: {…} | null, "effects"?: {…} | null (an image's or a shape's layer effects)}}`
- `menu.styleOf` — Get Style (Object); not undoable  
  `{"menu": id, "text" | "button" | "graphic": index}`
- `menu.orient` — Flip / Rotate (Object)  
  `{"menu": id, "texts"?: [index], "buttons"?: [index], "graphics"?: [index], "flip"?: "horizontal" | "vertical", "rotate"?: 90 | 180 | 270}`
- `menu.setAngle` — Set Angle (Object)  
  `{"menu": id, "texts"?: [index], "graphics"?: [index], "buttons"?: [index], "degrees": number (clockwise, in steps of 0.1°)}`
- `menu.addGuide` — Add Guide (Menu)  
  `{"menu": id, "orientation": "horizontal" | "vertical", "position": n}`
- `menu.moveGuide` — Move Guide (Menu)  
  `{"menu": id, "index": n, "position": n}`
- `menu.removeGuide` — Delete Guide (Menu)  
  `{"menu": id, "index": n}`
- `menu.clearGuides` — Clear Guides (Menu)  
  `{"menu": id}`
- `menu.setLayer` — Set Layer Visibility / Lock (Menu)  
  `{"menu": id, "kind": "button" | "text" | "graphic", "index": n, "hidden"?: bool, "locked"?: bool}`
- `menu.addImage` — Place Image (Menu)  
  `{"menu": id, "asset": id, "x"?: n, "y"?: n, "w"?: n, "h"?: n, "opacity"?: 1..100}`
- `menu.placePsdButton` — Place PSD Button (Library Button) (Menu)  
  `{"menu": id, "path": "button.psd", "x"?: n, "y"?: n (the PSD's top left goes there; left out: centred)} → {"graphic": index, "button": index}`
- `menu.addShape` — Place Shape (Menu)  
  `{"menu": id, "shape": "rectangle" | "roundedRectangle" | "ellipse", "color"?: "#RRGGBB", "x"?: n, "y"?: n, "w"?: n, "h"?: n, "opacity"?: 1..100}`
- `menu.placeLayers` — Place Layers (Library Layer Set / Replacement Layer) (Menu)  
  `{"menu": id, "graphics": [a menu graphic (as the project file holds it), ...] (bottom first), "x"?: n, "y"?: n (the top left of them all goes there; left out: where they were)} → {"graphics": [index, ...]}`
- `menu.setEffects` — Set Layer Effects (Object)  
  `{"menu": id, "graphic" | "text" | "button": index (an image or a shape / a text / a button's text), "effects": {"stroke"?: {"size", "color": [r, g, b], "opacity"}, "outerGlow"? / "innerGlow"?: {"size", "spread", "color", "opacity"}, "bevel"?: {"size", "angle", "highlight", "shadow"}, "overlay"?: {"color", "opacity"}} | null (none)}`
- `menu.setGraphic` — Change Graphic (Menu)  
  `{"menu": id, "index": n, "x"?: n, "y"?: n, "w"?: n, "h"?: n, "color"?: "#RRGGBB", "shape"?: string, "asset"?: id, "opacity"?: 1..100, "replacement"?: bool (Encore's replacement layer)}`
- `menu.moveGraphic` — Change Graphic Order (Menu)  
  `{"menu": id, "from": n, "to": n}`
- `menu.convertToButton` — Convert to Button (Menu); Ctrl+B (Mac: ⌘B)  
  `{"menu": id, "text"?: n, "graphic"?: n}`
- `menu.convertToObject` — Convert to Object (Menu)  
  `{"menu": id, "button": n}`
- `menu.removeGraphic` — Delete Graphic (Menu)  
  `{"menu": id, "index": n}`
- `menu.pasteButtons` — Paste Buttons (Edit)  
  `{"menu": id, "buttons": [{"label": string, "rect": {"x": int, "y": int, "w": int, "h": int}, "target"?: Link, "autoActivate"?: bool, "button"?: Button (the whole button copied, as a project saves it; placed at rect)}]}`
- `menu.removeButtons` — Delete Buttons (Edit)  
  `{"menu": id, "buttons": [index]}`
- `menu.reorderButtons` — Reorder Button Numbers (Menu)  
  `{"menu": id, "order": [index]}`
- `menu.arrangeButtons` — Arrange (Object)  
  `{"menu": id, "buttons": [index], "arrange": "front" | "forward" | "backward" | "back"}`
- `menu.alignButtons` — Align (Object)  
  `{"menu": id, "buttons": [index], "align": "left" | "center" | "right" | "top" | "middle" | "bottom", "safeArea"?: bool}`
- `menu.distributeButtons` — Distribute (Object)  
  `{"menu": id, "buttons": [index], "axis": "horizontal" | "vertical", "safeArea"?: bool}`

## 25.12 Buttons (`button`)

- `button.setLabelOffset` — Set Button Text Position (Button)  
  `{"menu": id, "button": index, "x": int, "y": int} (the offset from where it was; outside the button, the button grows)`
- `button.setThumbnailOffset` — Set Button Video Thumbnail Position (Button)  
  `{"menu": id, "button": index, "x": int, "y": int} (the offset from where it was; outside the button, the button grows)`
- `button.setThumbnailArea` — Set Button Video Thumbnail Area (Button)  
  `{"menu": id, "button": index, "area": {"x": int, "y": int, "w": int, "h": int}} (frame coordinates, inside the button)`
- `button.setRect` — Set Button Position and Size (Button)  
  `{"menu": id, "button": index, "rect": {"x": int, "y": int, "w": int, "h": int}}`
- `button.setLink` — Set Link (Button)  
  `{"menu": id, "button": index, "target": Link}`
- `button.setStreams` — Set Button Audio / Subtitle (Button)  
  `{"menu": id, "button": index, "audio"?: 1..8 | null, "subtitle"?: 1..32 | "off" | null}`
- `button.setKind` — Set Button Kind (Button)  
  `{"menu": id, "button": index, "kind": "normal" | "chapter" | "next" | "previous" | "main"}`
- `button.setTextSubpicture` — Set Create Text Subpicture (Button)  
  `{"menu": id, "button": index, "on": bool}`
- `button.createSubpicture` — Create Subpicture (Button)  
  `{"menu": id, "buttons": [index, ...]}`
- `button.pasteSubpicture` — Paste as Subpicture (Edit); Shift+Ctrl+V (Mac: ⇧⌘V)  
  `{"menu": id, "button": index, "graphic": a menu graphic (as the project file holds it)}`
- `button.setSubpicture` — Set Button Subpicture (Button)  
  `{"menu": id, "button": index, "path": "highlight.png" | null}`
- `button.setTransition` — Set Button Transition (Button)  
  `{"menu": id, "button": index, "asset": video asset id | null}`
- `button.setOverride` — Set Button Override (Button)  
  `{"menu": id, "button": index, "target": Link | null}`
- `button.setLabel` — Set Label (Button)  
  `{"menu": id, "button": index, "label": string}`
- `button.setRoutes` — Set Button Routes (Button)  
  `{"menu": id, "button": index, "up"?: n, "down"?: n, "left"?: n, "right"?: n}`
- `button.setName` — Set Button Name (Button)  
  `{"menu": id, "button": index, "name": string}`
- `button.setNameOptions` — Set Button Name Sync (Button)  
  `{"menu": id, "button": index, "syncName"?: bool, "nameFromLink"?: bool}`
- `button.setHighlightGroup` — Set Button Highlight Group (Button)  
  `{"menu": id, "button": index, "group": 1..3}`
- `button.setAutoActivate` — Set Auto Activate (Button)  
  `{"menu": id, "button": index, "on": bool}`
- `button.setLabelFormat` — Set Button Text Format (Button)  
  `{"menu": id, "button": index, "fontStyle"?: string | null, "bold"?: bool, "italic"?: bool, "underline"?: bool, "strikethrough"?: bool, "caps"?: "normal" | "all" | "small", "align"?: "left" | "center" | "right" | "justify", "tracking"?: -1000..1000, "linePitch"?: 1..1000 | null (auto, 120 % of the size), "leading"?: -100..200, "kerning"?: true (metrics) | false | -1000..1000 (1/1000 em), "baseline"?: -100..100, "verticalScale"?: 1..1000, "horizontalScale"?: 1..1000, "script"?: "normal" | "superscript" | "subscript", "antialias"?: "none" | "crisp" | "strong" | "smooth" | "sharp", "tsume"?: 0..100, "mojikumi"?: "none" | "punctuationHalf" | "lineEndHalf" | "lineEndFull" | "punctuationFull", "kinsoku"?: "none" | "weak" | "strong", "kinsokuMethod"?: "pushInFirst" | "pushOutFirst" | "pushOutOnly", "hangingPunctuation"?: bool}`
- `button.setRects` — Move Buttons (Button)  
  `{"menu": id, "rects": [{"button": index, "rect": {"x": int, "y": int, "w": int, "h": int}}]}`

## 25.13 Menu color sets (`menucolorset`)

- `menucolorset.save` — New Menu Color Set (Menu)  
  `{"name": string, "colorSet": a colour set (as menu.replaceColorSet takes)}`
- `menucolorset.delete` — Delete Menu Color Set (Menu)  
  `{"name": string}`
- `menucolorset.export` — Export Menu Color Set (Menu); not undoable  
  `{"path": string, "colorSet": a colour set}`
- `menucolorset.read` — Read Menu Color Set (Menu); not undoable  
  `{"path": string} -> {"colorSet": a colour set}`

## 25.14 The Library (`library`)

- `library.list` — Library Items (Library); not undoable  
  `{}`
- `library.newMenu` — New Menu from Library (Library)  
  `{"preset"?: string, "spec"?: MenuSpec, "name"?: string, "labels"?: [string]}`
- `library.place` — Place Library Button (Library)  
  `{"menu": id, "preset"?: string, "button"?: ButtonSpec, "label"?: string, "x"?: n, "y"?: n (the button's centre, frame pixels: where it was dropped)}`
- `library.chapterIndex` — Create Chapter Index (Menu)  
  `{"timeline": id, "name": string, "perPage"?: count, "labels"?: [string], "previous"?: string, "next"?: string}`
- `library.setBackground` — Set Library Background (Library)  
  `{"menu": id, "preset": string}`

## 25.15 First play and the title button (`nav`)

- `nav.setFirstPlay` — Set First Play (Navigation)  
  `{"target": Link}`
- `nav.setFirstPlayOverride` — Set Disc Override (Disc)  
  `{"target": Link | null}`
- `nav.setTitleRemote` — Set Title Button (Navigation)  
  `{"target": Link}`

## 25.16 The Flowchart (`flowchart`)

- `flowchart.moveNode` — Move Flowchart Node (Flowchart)  
  `{"node": item id | 0 (the disc), "x": 0..100000, "y": 0..100000}`
- `flowchart.link` — Set Link (Flowchart)  
  `{"command": a link command's id, "params": its params, "node": the item it links to}`
- `flowchart.arrange` — Auto Layout (Flowchart)  
  `{"node"?: item id | 0 (the disc); without it, every node}`

## 25.17 The disc (`disc`)

- `disc.setName` — Set Disc Name (Disc)  
  `{"name": string}`
- `disc.setRomContent` — Set ROM Content Folder (Disc)  
  `{"path": string | null}`
- `disc.setLabel` — Set Disc Label (Disc)  
  `{"path": string | null}`
- `disc.setDescription` — Set Disc Description (Disc)  
  `{"description": string}`
- `disc.setUserOps` — Set Disc User Operations (Disc)  
  `{"prohibited": ["fastForward", ...]}`
- `disc.setAudio` — Set Disc Audio (Disc)  
  `{"track": 1..8 | null}`
- `disc.setAudioLanguage` — Set Disc Audio Language (Disc)  
  `{"language": "ja" | null}`
- `disc.setLayerBreak` — Set Layer Break (Disc)  
  `{"timeline": id, "time": ticks | "timecode": "00;45;12;15"} | {"timeline": null} (automatic)`
- `disc.setSubtitle` — Set Disc Subtitle (Disc)  
  `{"track": 1..32 | "off" | null}`
- `disc.setKind` — Set Disc Kind (Disc)  
  `{"kind": "dvd"|"bluRay"}`
- `disc.setStandard` — Set TV Standard (Disc)  
  `{"standard": "ntsc"|"pal"}`
- `disc.setAspect` — Set Aspect Ratio (Disc)  
  `{"aspect": "4:3"|"16:9"}`
- `disc.setBlurayVideo` — Set Blu-ray Video (Disc)  
  `{"video": "sd"|"1080p23.976"|"1080p24"|"1080i59.94"|"1080i50"|"1440p23.976"|"1440p24"|"1440i59.94"|"1440i50"|"720p59.94"|"720p50"|"720p23.976"|"720p24"}`
- `disc.matchSourceFrameRate` — Same as Source Frame Rate (Disc)  
  `{"asset": id (a video asset)}`
- `disc.setBlurayCodec` — Set Blu-ray Codec (Disc)  
  `{"codec": "auto"|"h264"|"mpeg2"}`
- `disc.setBlurayRejectAudioTail` — Reject Blu-ray Audio Truncation (Disc)  
  `{"on": bool}`
- `disc.setBlurayRequireFlacLpcm` — Require LPCM for FLAC (Disc)  
  `{"on": bool}`
- `disc.setBluraySourceVideoOnly` — Keep Blu-ray Source Video Unless Transcode Is Selected (Disc)  
  `{"on": bool}`
- `disc.setCapacity` — Set Capacity (Disc)  
  `{"capacity": "dvd5"|"dvd9"|"bd25"|"bd50"|"bd100"|"bd128"|{"custom":{"bytes":n}}}`
- `disc.setParentalLevel` — Set Parental Level (Disc)  
  `{"level": 0..8}`
- `disc.setRegions` — Set Regions (Disc)  
  `{"regions": [1..8]}`
- `disc.setMenuOptions` — Change Menu Preferences (Edit ▸ Preferences)  
  `{"vertical"?: bool, "verticalWrap"?: bool, "verticalWrapMode"?: "same" | "next", "horizontal"?: bool, "horizontalWrap"?: bool, "horizontalWrapMode"?: "same" | "next", "excludeNextPrevious"?: bool, "syncButtonNames"?: bool, "nameButtonsFromLinks"?: bool}`
- `disc.usage` — Estimate Disc Usage (Disc); not undoable  
  `{}`

## 25.18 Blu-ray discs (`bluray`)

- `bluray.playlists` — Blu-ray Playlists (File ▸ Import); not undoable  
  `{"path": string (a drive, a disc folder, BDMV, .mpls)} → {"folder", "title", "main", "playlists": [{"playlist", "seconds", "chapters", "clips", "audio", "subtitles", "missing"?, "hevc"?, "error"?}]}`

## 25.19 FilmCraft (`filmcraft`)

- `filmcraft.sequences` — FilmCraft Project Sequences (Timeline); not undoable  
  `{"path": string (.fcproj)}`

## 25.20 The Project Preview (`preview`)

- `preview.open` — Open Preview (Preview); not undoable  
  `{"path"?: "a built disc: its VIDEO_TS folder, the folder holding BDMV, a disc image (.iso) or a DDP image's folder, read in place (without it, from the project without building)", "menu"?: the VMGM's PGCN, "button"?: n (with menu, the button selected; from 1), "title"?: n, "chapter"?: n, "parentalLevel"?: 1..8 (the player's parental level; a built Blu-ray reads it as an age in PSR13), "audioLanguage"?: "en" and so on (a built Blu-ray: the player's audio language), "subtitleLanguage"?: the same for subtitles, "country"?: "JP" and so on (the player's country, ISO 3166, which picks a DVD parental block's version; default US)}`
- `preview.key` — Remote Control Key (Preview); not undoable  
  `{"key": "up"|"down"|"left"|"right"|"enter"|"finish"|"menu"|"title"|"next"|"previous"|"1" to "9" (the menu's button of that number, pressed)}`
- `preview.chapter` — Go to Chapter (Preview); not undoable  
  `{"chapter": n}`
- `preview.streams` — Choose Audio and Subtitles (Preview); not undoable  
  `{"audio"?: 1..8, "subtitle"?: 1..32 | "off"}`
- `preview.state` — Preview State (Preview); not undoable  
  `{}`
- `preview.close` — Close Preview (Preview); not undoable  
  `{}`

## 25.21 Building (`build`)

- `build.start` — Build (File); not undoable  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "audioLanguage"?: "ja"}`
- `build.transcode` — Transcode Now (File ▸ Transcode); not undoable  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "asset"?: id (only the timelines that use that asset; without it, the whole project)}`
- `build.revert` — Revert to Original (File ▸ Transcode); not undoable  
  `{"output": "folder" | "iso" | "ddp" (DVD only), "path": string, "cache"?: string, "asset": id} → {"removed": the number of files removed}`
