# Serato: early research

Research from before any code; what is built is in `serato-format.md`. The
owner runs Serato DJ Pro 4.0.7. Collected 2026-12-28 from the projects named; none of it has
been checked against a real Serato stick.

- Serato DJ Pro 4 and 5 keep the library in SQLite
  (`~/Library/Application Support/Serato/Library/master.sqlite`,
  `root.sqlite`). The rb2serato README reports that 4 still imports a changed
  `_Serato_/database V2` and `Subcrates/*.crate` at start-up (macOS, one
  author's observation), and that crates for tracks on a drive live in that
  drive's own `_Serato_`. [UNKNOWN] for external drives in 4 and 5.
- Tags: ID3 `GEOB` frames `Serato Markers2`, `Serato Markers_` and
  `Serato BeatGrid` in MP3, AIFF and WAV; `----:com.serato.dj:*` atoms in M4A;
  triseratops lists Markers2 and BeatGrid for FLAC.
- Lexicon says Serato 5 keeps beat grids in a new, unnamed tag, with at most
  128 markers.
- At most 8 hot cues. A WAV must be typed `wave` in `database V2`. Serato must
  be closed while its files are written.
- rb2serato measured MP3 positions a median of 8 ms before rekordbox's.
- `triseratops` 0.1.0 and 0.2.0 are MPL-2.0; 0.0.x were AGPL-3.0-or-later.
- Tagging has to be a step inside `rbl-export`, as CDJ conversion is. A pass
  afterwards would change files against the manifest, and the next sync could
  replace them with untagged copies. Tags go on USB copies only
  (`docs/decisions.md`).
