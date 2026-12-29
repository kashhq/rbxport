# Serato formats, as `rbl-serato` reads them

Browsing and importing only read the stick. Nothing here writes to it; tags are
written only to USB copies made by an export, never to the collection's files.

Sources: [DOC] Holzhaus/serato-tags, triseratops and the Mixxx wiki and source;
[OBS] a Serato DJ Pro 4.0.7 library and 524 MP3 files it tagged, on macOS.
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
  both exist; 4.0.7 wrote none [OBS], so it is not read. Files from older
  versions may differ.
