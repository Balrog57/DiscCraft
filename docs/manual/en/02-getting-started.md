# 2. Getting Started

[Contents](README.md) · Previous: [1. About DiscCraft](01-about.md#1-about-disccraft) · Next: [3. Making Your First DVD](03-tutorial.md#3-making-your-first-dvd)

> **In this chapter**
>
> - Launch DiscCraft and create a new project
> - Save the project
> - Learn where settings are stored

## 2.1 Welcome Screen

When you launch the application, the welcome screen opens.

![Welcome screen](../images/en/getting-started/welcome.png)

- **Recent Projects**: Files you have opened before (up to 10). Click a row to open it. Right-click and choose **Remove
  from List** to remove it from the list (the file is not deleted). Missing files appear grayed out and cannot be
  opened.
- **New Project**: Opens the New Project dialog
- **Open Project…**: Select a `.dcproj` file
- **Exit**: Quit the application

After closing the welcome screen, you can do the same things with **File ▸ New ▸ Project** (Ctrl+N) and **File ▸ Open
Project…** (Ctrl+O).

Opening a `.dcproj` from Explorer or another file manager while DiscCraft runs starts no second DiscCraft: the running
one comes to the front and opens the project (asking first about unsaved changes). A project that is open already stays
as it is.

## 2.2 New Project

The **New Project** dialog has two tabs: **Basic** and **Advanced**.

![New Project dialog (Basic)](../images/en/getting-started/new-project.png)

| Tab | Items |
|---|---|
| Basic | Name, Location, Authoring mode (DVD / Blu-ray), TV standard (NTSC / PAL), Blu-ray video format (Blu-ray only), Transcode settings summary |
| Advanced | Aspect ratio (4:3 / 16:9), Disc capacity (DVD5 / DVD9, BD25 / BD50 / BD100 / BD128) |

- Location starts as the folder of your last project, or your Documents folder (on Linux, the one your desktop names).
- If you leave Location empty, you will be asked for a location when saving.
- If Location is a relative path such as "discs" (one that does not start with a drive or /), that folder is made inside your Documents folder.
- You can change the TV standard later in the disc's properties. Where the clips are cut, where the sounds are, and the
  chapters move to the nearest frame at the same time.
- The default TV standard can be changed in [Preferences](18-preferences.md#18-preferences).
- New Blu-ray projects are HD (NTSC is 1920 x 1080 at 23.976 fps, PAL is H.264 1080i at 25 fps. Both match the New
  Project dialog in Encore). Files that match the format are placed on the disc as is; files that do not match are
  converted (by default, average 12 Mbps H.264, and average 25 Mbps MPEG-2 for 1080i. If there is room on the disc,
  these are raised to use available space—H.264 up to 25 Mbps, MPEG-2 up to 32 Mbps—and lowered if they do not fit). If
  you set the Blu-ray video format to **SD (MPEG-2)**, HD assets are downscaled and converted to SD.
- Pressing **OK** creates `<Location>/<Name>.dcproj` immediately and starts editing.

Items that can be changed later: Authoring mode, Blu-ray video format, aspect ratio, and capacity via **File ▸ Project
Settings…**; disc name and capacity via **Disc Info** in the **Build** panel; general disc settings (including Blu-ray
video size SD (MPEG-2) / HD (H.264), and Blu-ray codecs **Automatic (MPEG-2 for SD and 1080i)**, **H.264 (every
format)**, and **MPEG-2 (every format)**) via the **Disc** panel.

## 2.3 Saving

- Choose **File ▸ Save** (Ctrl+S). The project is also saved first when building.
- Choose **File ▸ Save As…** (Shift+Ctrl+S)
- If you try to close, reopen, or exit the application with unsaved changes, a confirmation dialog appears.

The project (`.dcproj`) is a JSON text file. Assets are not copied; they are referenced by path. If you move assets to
another location, they become "Offline," so use **Replace Asset…** to specify the new location. Show it one file, and it
finds the others that moved with it.

Files that DiscCraft makes for the project go into folders beside it:

| Folder | Contents |
|---|---|
| `<Project>.menus` | PSD files of menus edited in PhotoCraft or similar tools, pictures placed from the Library, EffectCraft projects and movies |
| `<Project>.subtitles` | Subtitles and DTS sound taken out of videos and discs |
| `<Project>.cache` | Converted video and audio ([14.6](14-build.md#146-about-output)). It is only there to save time: what is missing is converted again |

What was made before the first save is put there when you save. When you move the project to another folder or another
PC, take `.menus` and `.subtitles` along with it, and the assets too.

## 2.4 Where Settings Are Stored

Workspace layout, display language, recent projects, and table column widths are saved in a settings file.

| Location | Contents |
|---|---|
| Windows: `%APPDATA%\disccraft\config.toml`<br>Other: `~/.config/disccraft/config.toml` (in `$XDG_CONFIG_HOME/disccraft` where that variable is set) | Workspace, panel layout, display language, recent projects, default TV standard, preferences. An older version's `workspace.json` is moved here the first time DiscCraft starts, and left where it is. Saving cannot leave the file half-written, and the previous contents are kept as a backup; a damaged file is set aside and the defaults are used |
| `library.json` in the same folder | Your own menus, buttons, backgrounds, text items, layer sets, and replacement layers added to the Library. Your own styles added in the Styles panel are in `styles.json`. Both are written in a way that a stop half-way does not damage. A file that cannot be read is not written over as empty: it is moved to `library.unreadable.json` (`styles.unreadable.json`) and kept. Items a newer version of DiscCraft added that this version does not know are kept as they are and written back |
| `Recovery` in the same folder | Autosaved copies of a project with unsaved changes ([18.1](18-preferences.md#181-general)). They go when the project is saved or closed, or when DiscCraft quits; one stays only when DiscCraft ends unexpectedly, and the next start offers to recover it |
| `logs` in the same folder | The logs: `disccraft.log` of this run, `disccraft.1.log` / `disccraft.2.log` of the two runs before, and `crash-<day>.log` when DiscCraft ended unexpectedly |
