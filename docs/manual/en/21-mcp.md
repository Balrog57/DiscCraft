# 21. Using DiscCraft from AI Agents (MCP)

[Contents](README.md) · Previous: [20. Command Line and Scripts](20-command-line.md#20-command-line-and-scripts) · Next: [22. Limits and Rules](22-limits.md#22-limits-and-rules)

> **In this chapter**
>
> - Use DiscCraft from AI agents
> - Choose the folders the agent may read and write ([21.1](#211-the-folders-the-tools-may-use))
> - Drive the open DiscCraft window from AI agents and scripts ([21.2](#212-driving-the-running-disccraft---bridge))

`disccraft-cli mcp` runs as an MCP server (JSON-RPC over standard input/output). There are three tools.

| Tool | Description |
|---|---|
| `disccraft_commands` | List of commands (ID, display name, menu, shortcut, parameters) |
| `disccraft_execute` | Execute one command with parameters |
| `disccraft_inspect` | Inspect the current project and check results |

The server runs on the MCP machinery the Craft apps share (craft-libs' craft-mcp-server). It speaks protocol versions
2025-06-18, 2025-03-26 and 2024-11-05, and answers a version it does not know with 2025-06-18. `disccraft_commands` and
`disccraft_inspect` are announced as read-only tools, `disccraft_execute` as one that may write files (saving, building
and writing discs are commands too). A tool's arguments must match its listing (`command` present, no unknown
arguments, `params` an object), or the call is an error.

The server does not start without the folders the tools may use: `--automation-read-root` and
`--automation-write-root`, each given once or more ([21.1](#211-the-folders-the-tools-may-use)). In your MCP client, register `<repository path>/target/release/disccraft-cli` as the command with
`mcp --automation-read-root <FOLDER> --automation-write-root <FOLDER>` as its arguments (connected over stdio).

## 21.1 The folders the tools may use

An agent reaches files only through the commands it runs, and those commands read and write only inside the folders
given when the server starts. Give the folders that hold the media and projects as read roots, and the folders that
projects, built discs and exported files go to as write roots. The same folder may be both; a folder inside a root is
inside it too.

| Option | What it allows |
|---|---|
| `--automation-read-root <FOLDER>` | Reading: opening projects, importing media, menus' PSDs, subtitles, colour sets, Blu-ray discs, the ROM content and the disc label, and the Project Preview of a built disc |
| `--automation-write-root <FOLDER>` | Writing: saving the project, building (the disc, the image and the transcode cache), and exporting frames, subtitles and colour sets |

- Without either option the server stops with an error before it serves anything, and a folder that does not exist
  is refused the same way.
- A command that names a file outside the roots is not run; the tool's result says which file and which roots.
- Opening a project whose media (or other files it refers to) lie outside the read roots is refused: give their
  folder as a read root too.
- **Save** without a path writes the project's own file, so that file must lie inside a write root. Commands that may
  take subtitles out of a video (into the `<project>.subtitles` folder beside the project) also need that folder
  inside a write root once the project is saved.
- Paths are compared after `..` and links are resolved, so a path that only looks as if it were inside a root is
  refused. A relative path is taken from the folder the server was started in, and handed to the command as a full
  path.
- Not covered: DiscCraft's own files (settings, caches, the temporary folder), and the files that a Craft document
  (such as an EffectCraft project) refers to inside itself, which that app opens.

## 21.2 Driving the running DiscCraft (--bridge)

`disccraft-cli mcp` has a project of its own; with `--bridge` it drives the DiscCraft window that is open instead.
What the tools add appears in the window at once and can be undone there with **Edit ▸ Undo**. A tool that returns
the window's picture, `disccraft_screenshot`, is added.

1. Make a session token (64 hexadecimal characters) and put it in the environment variable `DISCCRAFT_CONTROL_TOKEN`.
   In PowerShell:
   `$env:DISCCRAFT_CONTROL_TOKEN = -join (1..32 | % { '{0:x2}' -f (Get-Random -Maximum 256) })`;
   elsewhere for example `export DISCCRAFT_CONTROL_TOKEN=$(openssl rand -hex 32)`.
2. Start DiscCraft from the same environment with `--control` and a port: `disccraft --control 9886`.
3. In your MCP client, register `disccraft-cli` as the command with `mcp --bridge 127.0.0.1:9886` and the folders
   ([21.1](#211-the-folders-the-tools-may-use)) as its arguments, and give it the same `DISCCRAFT_CONTROL_TOKEN` in
   its environment. The folders apply to what the tools ask the window to do, and **Save** without a path checks the
   file of the project open in the window.

| Tool | Description |
|---|---|
| `disccraft_commands` | List of commands (the bridge's own: the same as a DiscCraft of the same version) |
| `disccraft_execute` | Execute a command on the window's project (its result also shows in the status bar) |
| `disccraft_inspect` | Inspect the window's project and its check results |
| `disccraft_screenshot` | The window as it is now (PNG) |

> **Details**
>
> - The control channel opens only with `--control`. It listens on `127.0.0.1` only, so other computers cannot reach
>   it, and it does not open unless `DISCCRAFT_CONTROL_TOKEN` holds 64 hexadecimal characters (the status bar says why).
> - Requests are one JSON object a line (`{"id", "token", "method", "params"}`). A request whose token does not match,
>   a line that is not JSON, or one longer than 16 MiB gets one error and the connection is closed. At most 16
>   connections are served at once, and one idle for two minutes is closed.
> - Methods: `ping`, `status` (the project's file, whether it has unsaved changes, the status bar's text, the interface
>   language), `command` (`{"command", "params"}`), `inspect`, `screenshot` (`{"png": base64, "width", "height"}`).
> - `--bridge` accepts loopback addresses only (`127.0.0.1`, `localhost`, `[::1]`).
> - Do not put the token on a command line: give it only to DiscCraft and the bridge, through the same environment
>   variable.
