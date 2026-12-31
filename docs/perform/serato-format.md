# Serato formats, as `rbl-serato` reads and writes them

Browsing and importing only read the stick. Only an export writes to it, and
tags go only on the USB copies it makes, never on the collection's files.

Sources: [DOC] Holzhaus/serato-tags, triseratops and the Mixxx wiki and source;
[OBS] a Serato DJ Pro 4.0.7 library on macOS and 524 MP3 files with Serato tags.
Serato itself wrote 496 of their grids (GEOB encoding 0). The other 28, and all
35 files with cues, were converted by another tool (encoding 3, ID3 2.4,
rekordbox's pad colours), so no cue written by Serato has been seen.
No Serato stick has been read yet: [UNKNOWN] whether 4.x keeps the older files
below up to date on an external drive.

## Library

- 4.0.7 keeps its main library in SQLite (`Library/master.sqlite` and
  `root.sqlite`, schema 202) and tracks imports from and exports to the older
  files (`dbv2_status`, `last_seen_dbv2_library`) [OBS]. We read the older files.
- `_Serato_/database V2` and `Subcrates/*.crate` [DOC]: records of a 4-byte tag,
  a u32 BE length and content, no header. The tag's first letter is its type:
  `b` bool, `o`/`r` nested, `p` path and `t` text (UTF-16BE), `u` u32 BE.
  `s` is u16 or signed 32-bit, sources disagree; we read none. Unknown tags are
  skipped.
- Track `otrk`: `pfil` path, `tsng` title, `tart`, `talb`, `tgen`, `tcom`
  comment, `tlbl`, `tkey`, `tbpm`, `tlen`, `uadd` date added. Crate track:
  `otrk` holding `ptrk`.
- Paths are relative to the drive, no leading slash [DOC; OBS for the main
  drive]. `%%` in a crate's file name separates it from its parent [OBS].
- Not read: crate order (`neworder.pref`), smart crates (`Smart Crates/`).

## Pads

Cues keep their number, A to H. Serato numbers saved loops apart, but the
player and the FLX4 only reach A to H, so a loop takes its own number if no cue
has it, then the first free pad, and I to P (listed, on no pad) only when full.

## Import

Import Playlist on a crate runs upstream's import: files are copied off the
stick, then the playlist and tracks are written in one transaction. What each
new track then gets comes from the copy's own tags and audio:

- cues and loops on the pads above, in the nearest rekordbox colour;
- Serato's grid and its tempo, or our own analysis when the file has no grid;
- rekordbox waveforms drawn from the audio; the key, when the collection has
  one of that name.

If the app stops before a new track has these, importing the crate again or
analysing the track (loading it on a deck does) finishes it from the copy.
A crate that lists a file no longer on the stick is not imported, as upstream
does with a rekordbox playlist; the error names the file.

A track already imported is matched and left alone, as with a rekordbox stick.
A song the collection has at another path is copied again: Serato's files do
not say which collection track it is.

## Export

Export Playlist, Export Folder and Export Track list each stick three times:
"NAME (rekordbox)", "NAME (Serato)" and "NAME (rekordbox + Serato)". The last
runs both exports, Serato's first because it refuses while Serato is open, and
warns before it starts that the music goes on the stick twice. Tracks exported
on their own join the stick's Serato library in no crate. A track or playlist
dragged onto a stick is exported for rekordbox only. The Serato export writes:

- `Serato Music/<artist>/<album>/`: copies of the tracks, tagged with hot cues
  A to H, hot loops as saved loops, and the grid. They are apart from the
  rekordbox export's copies, so a stick for both holds the music twice. Memory
  cues and hot cues I to P have no place in Serato and stay behind. With no hot
  cue or no grid to write, the file's own Serato tag of that kind stays.
- `_Serato_/database V2` and one crate a playlist or folder. Records already
  there are kept byte for byte, and
  the database as first found is kept as `database V2.before-rbxport`. A
  database that cannot be read stops the export before anything is written.
- `Serato Music/.rbxport.json`: what was written, so the next export copies only
  what changed.

A crate changed in Serato keeps its order, additions and removals: tracks new to
the playlist go at its end. A crate of the same name that we did not write is
left alone and ours gets a number. A track whose source is missing keeps its
last copy and its place. The record is saved before each copy, so a stop never
makes our own copy look edited.

Nothing is deleted: a track taken off the playlist leaves the crate, not the
stick, and a renamed playlist gets a new crate beside the old one. Serato and
rekordbox must be closed.

Serato changes a copy when it analyses it, so a changed file says little. Cues
and grid are compared with what was written, each on its own: ours are updated,
ones set in Serato stay. The update goes into the copy as it is on the stick, so
its waveform, colours and tag edits stay too; a title changed in the collection
then reaches the crate list only for copies Serato has not touched. A copy whose
length differs from the source is another recording and is left alone.

## Seen in Serato DJ Pro 4.0.7

[OBS, 2026-12-31: 20 MP3s in one nested crate on a FAT32 stick, macOS.]

- On first sight it imports `database V2` and `Subcrates` into its own
  `_Serato_/Library/location.sqlite`, and keeps ours in `DBV2-legacy.zip`. When
  it quits it writes the older files again, and zips the ones before to
  `Export Backups`.
- All cues, names and colours showed and stayed. A cue set there landed in
  `Serato Markers2`, with a `Serato Markers_` beside it.
- It analysed 15 of the 20 by itself, adding `Serato Autotags` and `Serato
  Overview`, and **replaced the grid of 13**: 10 by up to 22 ms, 3 by over 100.
  `BPMLOCK` was 0 then. It is 1 now, and `bbgl` in the library record.
- [UNKNOWN] Whether the lock stops that, how hot loops show, and whether a
  second export is noticed. `last_seen_dbv2_library` holds the size and MD5 of
  `database V2`, so probably.

Evidence for the layouts:

- Crates: `new_crate` reproduced two of 4.0.7's own crate files exactly, by the
  MD5 in its `root.sqlite` (337 and 8519 bytes) [OBS].
- `database V2`: fields as read from 4.0.7's file; not proven byte for byte.
- Tags: read back after every write. Tested on MP3, FLAC, M4A, WAV and AIFF
  copies: the decoded audio was the same, and in the MP3s so were the other
  tags. The same on 20 copies 4.0.7 had analysed: its own tags stayed.
- FLAC is written by our own code: lofty 0.22.4 overwrites the first audio byte
  of a FLAC whose header does not end in padding [OBS]. Upstream's tag writer
  (`rbl_db::key_tag`) has its own FLAC code as well.

## Known limits

- Cue marks do not show in the track list: it would mean reading every file.
- A crate holding both tracks and crates opens expanded.
- On a stick with both libraries, the metronome and waveform use rekordbox's
  analysis if that library was browsed first; the drawn grid is Serato's.

## Tags in audio files

- ID3 `GEOB` in MP3, WAV and AIFF. FLAC comments and M4A atoms are base64 of a
  MIME type, empty name and frame name, then the same content [DOC, untested on
  real files].
- `Serato Markers2`: `01 01` + base64 (line feeds, no padding, sometimes one
  character too many) of `01 01` + entries [OBS for cues; no loop seen].
  Stored colours are not the ones DJ Pro shows; the mapping is unknown [DOC].
- `Serato BeatGrid`: positions are seconds [OBS: consistent, not checked by ear].
- `Serato Markers_` is the older cue tag. The docs say Serato prefers it when
  both exist. 4.0.7 writes it beside the newer one when a cue is set [OBS], so
  it is not read; writing cues removes it. Files from older versions may differ.
