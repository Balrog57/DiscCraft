# Proposal: validate the authored disc before burning

DiscCraft can check a project before building, open an authored output in its preview, and compare a written disc with an image. Add a read-only structural check of the authored folder or ISO. This would give authors a fast diagnosis before opening an external player or spending media.

## First delivery

Reuse DiscCraft's DVD and Blu-ray structure readers, including the reader fixes tracked in [#38](https://github.com/mOqOm/DiscCraft/pull/38). Reopen the output from disk. Resolve references within that output and report the format, the file or object at fault, and the failing reference. Support authored DVD-Video and HDMV folders first, then apply the same checks to the file entries in an ISO.

- DVD-Video: check that title and menu references resolve to existing IFO, PGC and cell data. Compare the sector ranges against the extents of the authored files.
- Blu-ray HDMV: check First Playback and Top Menu targets, playlist play items and chapter marks, and the matching clip information and stream files. Validate that a mark belongs to its play item and falls within its playback interval.

Keep this independent of the in-memory project so it can also examine an older export. A successful result covers the structures checked. External playback and comparison with a burned disc remain separate observations.

## Acceptance examples

Generate short synthetic DVD and HDMV fixtures, author them, and confirm the untouched folder and corresponding ISO pass. Test each bad case on a copy:

1. Remove a referenced clip or title-set file.
2. Truncate a control table immediately after its header.
3. Put a Blu-ray mark outside the interval of its referenced play item.
4. Point First Playback or Top Menu at a missing movie object.

Check that each failure names the relevant file or reference and produces a failing CLI result. Compare an ISO and its corresponding folder to ensure they give the same result for the same structural problem. The structural check will complement the external player check in the workflow.

These cases come from regression checks exercised on authored BurnSmith outputs. This proposal defines observable behavior, with DiscCraft's own readers and implementations to be used.
