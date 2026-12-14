# 20. Command Line and Scripts

[Contents](README.md) · Previous: [19. Keyboard Shortcuts](19-shortcuts.md#19-keyboard-shortcuts) · Next: [21. Using DiscCraft from AI Agents (MCP)](21-mcp.md#21-using-disccraft-from-ai-agents-mcp)

> **In this chapter**
>
> - Create and build projects from the command line
> - Check the structure of a built disc

You can perform the same operations as in the GUI using `disccraft-cli` (building, inspecting projects, running
scripts). On Windows it is in the folder of `disccraft.exe` (`C:\Program Files\DiscCraft` when installed); for macOS it is
a download of its own (`disccraft-cli-…-macos-universal.zip`); the Linux packages install it as a command, and the
AppImage runs it with `disccraft-cli` as its first argument.

```
disccraft-cli commands [--json]
disccraft-cli exec <project.dcproj> <command> [params-json]
disccraft-cli run <project.dcproj> <script.jsonl>
disccraft-cli inspect <project.dcproj> [--json]
disccraft-cli build <project.dcproj> --out <dir>
disccraft-cli build <project.dcproj> --iso <file> [--cache <dir>] [--audio-language ja]
disccraft-cli build <project.dcproj> --ddp <dir>
disccraft-cli build-from <disc folder | .iso> --iso <file> | --out <dir> | --ddp <dir> [--name <name>]
disccraft-cli bd-chapters <D: | disc folder | .mpls> [--playlist 1 | --all] [--json | --ogm]
disccraft-cli check-disc <disc folder | .iso | DDP folder> [--json]
disccraft-cli disc-info [--recorder E:]
```

- `commands` lists the engine commands (ID, display name, menu location, shortcut, parameters). Use `--json` for JSON
  output. The same list is in [25. Command Reference](25-commands.md#25-command-reference)
- `exec` runs a single command and outputs the result as JSON. Its changes are saved to the project's file: the one
  named on the command line, and after `file.saveAs` the new one.
- `run` executes a JSON Lines script. Each line is one command in the format `{"command": "...", "params": {...}}`.
  Lines starting with `#` or `//` are ignored. A script may be up to 16 MB. What has changed at the end is saved to the file of the
  project the script is in then: after `file.open` or `file.saveAs` that one, not the one named on the command line.
  `file.open` and `file.new` in a script drop unsaved changes, so put a `file.save` before them.
- `inspect` provides a project summary (use `--json` for the JSON of `project.inspect`).
- `build` creates a folder with `--out`, an image with `--iso`, or a DVD DDP Image in that folder with `--ddp`. Use
  `--cache` to specify the location for converted assets, and `--audio-language` to specify the language (ISO 639-1) for
  audio tracks without a language tag. When a drive it writes to has less room than the disc and the conversions take, a
  warning on the standard error says so before the build starts (`warning: the build needs about 23000 MiB, …`). The need
  is an estimate, so the build goes on.
- `build-from` makes a disc from a disc made before, without a project (as the Build panel's **Source**: [14.6](14-build.md#146-about-output)): from a disc folder (a folder holding `VIDEO_TS` or `BDMV`, that folder, or a drive) an image with `--iso` or a DVD's DDP image with `--ddp`; from an image (`.iso`) a disc folder with `--out` or a DVD's DDP image with `--ddp`. A DVD or a Blu-ray, as the source is. `--name` gives the volume name of an image made from a folder (else it is made from the image's file name)
- `bd-chapters` lists Blu-ray playlists (length, number of chapters, clips) and the chapters of the longest main
  playlist (start times and lengths).

  > **Details**
  >
  > - You can specify a disc in a drive (`D:`), a disc folder, its `BDMV` or `PLAYLIST` folder, or a single `.mpls`
  >   file.
  > - Use `--playlist 2` for other playlists, `--all` for chapters of all playlists, `--json` for all data in seconds as
  >   JSON, and `--ogm` for the OGM chapter file format (`CHAPTER01=00:00:00.000`).
  > - This is useful when placing chapter points at the same positions as on a Blu-ray with the same video.
  > - Only playlists are read (playlists on encrypted discs are not encrypted, but their video cannot be used).
- `check-disc` checks the structure of a built DVD-Video or Blu-ray (HDMV) disc before you play or burn it. It reads
  the disc as it was built, without the project, and lists every broken reference or bound it finds with the file and
  the object in it. It exits with 1 when there is an error, so a script can stop there. Nothing is written.

  > **Details**
  >
  > - You can give the folder the disc was built into, its `VIDEO_TS` or `BDMV` folder, an image (`.iso`) or a DDP
  >   image's folder. An image is read in place, and its files are named as in the folder (`VIDEO_TS/VTS_01_0.IFO`,
  >   `BDMV/PLAYLIST/00001.mpls`).
  > - DVD-Video: each IFO and its BUP (there, the same, their own size against the file, every table inside it), the
  >   title sets `VIDEO_TS.IFO` lists, each title's title set, title number and chapter count, the programs and cells
  >   of each PGC (each cell inside its VOB files, on a VOBU start with the NAV pack of its VOB and cell), the VOBU and
  >   time maps, the jumps and links of the commands and menu buttons (titles, menus, PGCs, programs, lines, buttons),
  >   and in an image where each title set and VOB lies.
  > - Blu-ray: `index.bdmv`, `MovieObject.bdmv`, each playlist and clip information file (there, every block inside
  >   the file, the same as its copy under `BACKUP`), First Playback, Top Menu and each title to a movie object, the
  >   commands' movie objects, titles, playlists and marks, each play item's clip information and stream file and its
  >   IN and OUT inside the clip, each chapter mark inside its play item, each stream file as long as its clip says,
  >   and the menus' buttons (default buttons, neighbors, pictures and commands).
  > - Each problem is an error or a warning, with a kind (`missing-file`, `truncated`, `parse`, `backup`,
  >   `reference`, `range`, `size`, `layout`) and the numbers that failed, for example
  >   `error   [range] BDMV/PLAYLIST/00000.mpls, mark 2: at 135000 (45 kHz), outside play item 1's IN 0 to OUT 90000`.
  >   `--json` prints the same as JSON (`checked`, then `problems` with `severity`, `kind`, `file`, `object` and
  >   `message`).
  > - A disc that passes has the structures listed above right. Whether a player plays it is a separate check
  >   ([13. Previewing](13-preview.md#13-previewing) and a player), and so is whether a written disc reads back the
  >   same as its image (`verify`, in [14. Building](14-build.md#14-building)).
  > - A DVD made by another tool is read within the format's range too (its tables in another order, title set menus
  >   with their `VTS_xx_0.VOB`, other values in the cell and subpicture stream fields, other audio and video
  >   attributes, a VMGM of commands only without `VIDEO_TS.VOB`, cell commands, which DiscCraft does not write).
  >   Structures DiscCraft does not handle (cells of several angles, for example) are reported as `parse` errors.
  >   Jumps into a title set (to its menus and titles) and to the VMGM's title menu are checked for a target too, and
  >   so is the cell command a cell names. Such a disc also plays from its title set's menus in the preview (`path` of
  >   `preview.open`), and the cell commands run when a title is finished (`finish`) or a menu runs out.
- `disc-info` outputs information reported by the drive about the disc in the recorder: media IDs for DVD+R and DVD+RW,
  whether it is blank, appendable, or closed, the number of sessions, start and size per track, whether space is
  reserved, if it is empty, the next write position, the last written sector, and for dual-layer discs, layer 0 (a
  previous interrupted write might exist on a blank DVD+R DL), and for rewritable discs, the sizes that the drive can
  format them to. Nothing is written. Use this to check what remains on a
  disc that failed to write (Windows. `recorders` and `burn` are described in [Building](14-build.md#14-building)).
