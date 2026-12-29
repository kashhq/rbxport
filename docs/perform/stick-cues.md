# Cues on a USB track

A track loaded from a device's Device Library or OneLibrary can have its hot
cues, memory cues and loops saved, cleared, moved to another pad, recoloured
and named, from the screen or the controller's pads. A track opened from
Explorer still cannot: it has no library to keep them in.

## Where an edit goes

| Place | Holds | Edited |
| --- | --- | --- |
| `.DAT` `PCOB` | memory cues, hot cues A-C | with the cue |
| `.EXT` `PCOB` | hot cues D-P | with the cue |
| `.EXT` `PCO2` | every cue, with colour and comment; what the deck shows | with the cue |
| `exportLibrary.db` `cue` | rows for some tracks | only when the track already has rows |
| `export.pdb` | no cues | never |

`rbl_anlz::cue_edit` changes the lists, `rbl_onelibrary::cues` repeats the
change in the rows, and `rbl_export::device_library::cue_write` publishes both
in one journaled publication, as a grid edit is
(`docs/reference/device-grid-edits.md`). Cues an edit does not name keep their
bytes. `src-tauri/src/grid/stick_cues.rs` is the command.

A cue on a stick has no id. The UI names it by slot and points
(`src/perform/stickCues.ts`), and an edit whose cue is no longer there is
refused. Edits queue per stick, so quick pad presses are all saved.

## Refused

- rekordbox is running, or the row, files or databases changed meanwhile.
- A Hot Cue Bank on the stick uses the cue: changing it would change the bank.
- The `.EXT` has only the old cue lists: adding the new ones would hide them.
- Hot cues D-P, colours and comments on a track with no `.EXT`.
- Setting the Active Loop. It is read from the `.DAT` only, and the deck reads
  the `.EXT`, so the button could not show it. An existing one is kept.

There is no undo. The files as they were before the first edit are in the
app's grid backups under `devices/<volume>/`.

## SYNC and Import

SYNC still goes from the library to the stick: for a track it writes, the
library's cues replace these. Import brings them into the library first.

## Not known

- [OBS, upstream] A CDJ-3000 drew two hot cues from the `.EXT` that had no row
  in `exportLibrary.db`. [ASSUME] It does so for a cue we add to such a track.
- [ASSUME] The links between legacy memory entries follow their stored order.
- [UNKNOWN] An edited stick has not been loaded in a player or in rekordbox.
- The browser list's cue marks update when the playlist is opened again.
