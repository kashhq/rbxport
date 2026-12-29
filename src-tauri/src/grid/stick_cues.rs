//! Cue edits on a track played from a rekordbox USB (docs/perform/stick-cues.md).
//!
//! A child of `grid` because the write is the grid's: the same exact-row
//! check, write lease, backup and refusal while rekordbox runs. What differs
//! is what changes in the files (`rbl_anlz::cue_edit`) and that there is no
//! undo; the originals are in the editor's backups.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use rbl_anlz::cue_edit::{self, CueEdit, CueEditError, CueRef};
use rbl_anlz::cues::HotCueColourType;
use rbl_export::device_library::cue_write::{write_cues, CueWrite};
use rbl_export::device_library::{grid_write_lease, read_grid_track, GridFile};
use serde::Deserialize;
use tauri::State;

use super::{DeviceGrid, GridEditor};
use crate::commands::blocking;
use crate::device_library::{device_error, grid_assets, DeviceAssets};
use crate::dto::DeviceTrackSourceDto;
use crate::error::{AppError, AppResult, ErrorKind};
use crate::state::AppState;

/// A cue as `src/perform/stickCues.ts` names it: slot 0 is a memory cue.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StickCue {
    slot: u32,
    in_ms: u32,
    out_ms: Option<u32>,
}

impl From<StickCue> for CueRef {
    fn from(cue: StickCue) -> Self {
        Self { slot: cue.slot, in_ms: cue.in_ms, out_ms: cue.out_ms }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum StickCueEdit {
    /// `beat_loop` is a loop's length as numerator and denominator.
    Add { cue: StickCue, beat_loop: Option<(u16, u16)> },
    Delete { cues: Vec<StickCue> },
    Slot { cue: StickCue, to: u32 },
    Colour { cue: StickCue, colour: Option<u8> },
    Comment { cue: StickCue, comment: String },
}

impl StickCueEdit {
    fn name(&self) -> &'static str {
        match self {
            Self::Add { .. } => "add",
            Self::Delete { .. } => "delete",
            Self::Slot { .. } => "slot",
            Self::Colour { .. } => "colour",
            Self::Comment { .. } => "comment",
        }
    }
}

impl From<StickCueEdit> for CueEdit {
    fn from(edit: StickCueEdit) -> Self {
        match edit {
            StickCueEdit::Add { cue, beat_loop } => Self::Add { slot: cue.slot, in_ms: cue.in_ms, out_ms: cue.out_ms, beat_loop },
            StickCueEdit::Delete { cues } => Self::Delete { cues: cues.into_iter().map(Into::into).collect() },
            StickCueEdit::Slot { cue, to } => Self::Slot { cue: cue.into(), to },
            StickCueEdit::Colour { cue, colour } => Self::Colour { cue: cue.into(), colour },
            StickCueEdit::Comment { cue, comment } => Self::Comment { cue: cue.into(), comment },
        }
    }
}

fn refusal(error: CueEditError) -> AppError {
    let kind = match error {
        CueEditError::Stale | CueEditError::Occupied | CueEditError::Full => ErrorKind::Conflict,
        _ => ErrorKind::Malformed,
    };
    AppError::new(kind, error.to_string())
}

fn read(path: &Path) -> AppResult<(Vec<u8>, rbl_anlz::Anlz)> {
    let failed = |detail: String| AppError::new(ErrorKind::Internal, "The device cues could not be read.").with_detail(detail);
    // perf-ok: called from the command's blocking closure only
    let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
    let parsed = rbl_anlz::parse(&bytes).map_err(|e| failed(e.to_string()))?;
    Ok((bytes, parsed))
}

/// Applies one edit on the stick. Answers whether anything was written:
/// storing a memory cue where one already is writes nothing.
fn apply(editor: &GridEditor, assets: &DeviceAssets, edit: &CueEdit, colours: HotCueColourType, rekordbox_running: bool) -> AppResult<bool> {
    if rekordbox_running {
        return Err(AppError::new(ErrorKind::ReadOnly, "Quit rekordbox before editing cues on this USB so only one application writes it."));
    }
    let _editing = editor.editing.lock();
    let lease = grid_write_lease(&assets.mount).map_err(|e| device_error(&e))?;
    let (format, id) = assets.library
        .ok_or_else(|| AppError::new(ErrorKind::NotFound, "That track's device library is not known. Open it again from the device."))?;
    let current = read_grid_track(&assets.mount, format, id).map_err(|e| device_error(&e))?;
    if current.path != assets.audio || current.analysis_path != assets.analysis {
        return Err(AppError::new(ErrorKind::Malformed, "That device row changed. Reload it before editing its cues."));
    }
    if assets.analysis_dat().is_none() {
        return Err(AppError::new(ErrorKind::NotFound, "This track has no analysis on the USB, so it has nowhere to keep cues."));
    }
    let grid = DeviceGrid::of(assets)?;
    let (dat_bytes, dat) = read(&grid.dat)?;
    let ext = if grid.ext_present { Some(read(&grid.ext)?) } else { None };
    let edited = cue_edit::apply(&dat, ext.as_ref().map(|(_, parsed)| parsed), edit, colours).map_err(refusal)?;

    let mut files = Vec::new();
    let mut plan = |path: &Path, original: Vec<u8>, replacement: Vec<u8>| -> AppResult<()> {
        editor.back_up_device(path, &grid.backup_key(path)?)?;
        files.push(GridFile { path: grid.relative(path)?, original, replacement });
        Ok(())
    };
    if let Some(next) = edited.dat { plan(&grid.dat, dat_bytes, next)?; }
    if let (Some(next), Some((original, _))) = (edited.ext, ext) { plan(&grid.ext, original, next)?; }
    if files.is_empty() { return Ok(false); }

    let written: Vec<_> = files.iter().map(|file| (grid.mount.join(&file.path), blake3::hash(&file.replacement))).collect();
    let write = CueWrite { audio: assets.audio.clone(), track: id, files, rows: edited.rows };
    // Hand off to the writer's lease; the original bytes close this gap.
    drop(lease);
    write_cues(&grid.mount, format, &write).map_err(|e| device_error(&e))?;
    let mut known = editor.device_written.lock();
    known.retain(|(path, _)| !written.iter().any(|(file, _)| file == path));
    known.extend(written);
    Ok(true)
}

/// One cue edit to a track loaded from the Devices tree. Every deck showing
/// the track refetches its cues on `cues:changed`, as for a library track.
#[tauri::command]
pub async fn stick_cue_edit<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, Arc<AppState>>,
    editor: State<'_, Arc<GridEditor>>,
    track: String,
    source: DeviceTrackSourceDto,
    edit: StickCueEdit,
) -> AppResult<()> {
    let (state, editor, id) = (Arc::clone(&state), Arc::clone(&editor), track.clone());
    let written = blocking("stick_cue_edit", move || {
        let started = Instant::now();
        let name = edit.name();
        let assets = grid_assets(&source, &id)?;
        let result = apply(&editor, &assets, &edit.into(), state.hot_cue_colour(), rbl_db::is_rekordbox_app_running());
        let took_ms = started.elapsed().as_millis();
        match &result {
            Ok(written) => tracing::info!(edit = name, track = source.track_id, format = %source.format, written, took_ms, "stick cue edit"),
            Err(error) => tracing::warn!(edit = name, track = source.track_id, format = %source.format, took_ms, %error, "stick cue edit refused"),
        }
        result
    }).await?;
    if written { let _ = tauri::Emitter::emit(&app, "cues:changed", &track); }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use rbl_anlz::cues::ExportCue;
    use rbl_anlz::{Anlz, AnlzBuilder, Beat};
    use rbl_export::device_library::{self as stick, Format};

    const FORMATS: [Format; 2] = [Format::DeviceLibrary, Format::OneLibrary];

    struct Stick {
        src: tempfile::TempDir,
        dest: tempfile::TempDir,
        app: tempfile::TempDir,
        editor: GridEditor,
    }

    fn cues() -> Vec<ExportCue> {
        vec![
            ExportCue { kind: 1, time_ms: 1000, color_code: 46, comment: "Drop".into(), ..Default::default() },
            ExportCue { kind: 0, time_ms: 3000, loop_time_ms: Some(4000), ..Default::default() },
        ]
    }

    fn source_track(src: &Path, cues: Vec<ExportCue>) -> rbl_export::SourceTrack {
        let audio = src.join("source-1.mp3");
        std::fs::write(&audio, vec![1_u8; 2048]).unwrap();
        let beats = [Beat { beat_number: 1, tempo_x100: 12_000, time_ms: 0 }, Beat { beat_number: 2, tempo_x100: 12_000, time_ms: 500 }];
        rbl_export::SourceTrack {
            id: 1,
            source_path: audio,
            title: "Track 1".into(),
            bpm_x100: 12_000,
            duration_sec: 300,
            analysis: vec![
                ("DAT".to_owned(), AnlzBuilder::new().path("/x.mp3").beat_grid(&beats).finish()),
                ("EXT".to_owned(), AnlzBuilder::new().path("/x.mp3").finish()),
            ],
            cues: Some(cues),
            ..Default::default()
        }
    }

    impl Stick {
        fn new(cues: Vec<ExportCue>) -> Self {
            let (src, dest, app) = (tempfile::tempdir().unwrap(), crate::test_stick::stick(), tempfile::tempdir().unwrap());
            rbl_export::export(dest.path(), &[source_track(src.path(), cues)], &[]).unwrap();
            let editor = GridEditor::at(&app.path().join("app"));
            Self { src, dest, app, editor }
        }

        fn assets(&self, format: Format) -> DeviceAssets {
            let track = stick::read(self.dest.path(), format).unwrap().track(1).unwrap().clone();
            DeviceAssets {
                mount: self.dest.path().to_path_buf(),
                audio: track.path,
                analysis: track.analysis_path,
                artwork: String::new(),
                library: Some((format, 1)),
            }
        }

        fn edit(&self, format: Format, edit: &CueEdit) -> AppResult<bool> {
            apply(&self.editor, &self.assets(format), edit, HotCueColourType::Colorful, false)
        }

        fn anlz(&self, extension: &str) -> Anlz {
            let dat = self.assets(Format::DeviceLibrary).analysis_dat().unwrap();
            Anlz::read(&rbl_anlz::sibling(&dat, extension)).unwrap()
        }

        /// The stick's cue lists are what an export of `want` writes.
        fn assert_lists(&self, want: &[ExportCue]) {
            for (extension, extended) in [("DAT", false), ("EXT", true)] {
                let lists: Vec<_> = self.anlz(extension).sections.into_iter().filter(rbl_anlz::Section::is_cue_list).collect();
                assert_eq!(lists, rbl_anlz::cues::sections(want, extended), "{extension}");
            }
        }

        fn sql<T>(&self, run: impl FnOnce(&rusqlite::Connection) -> T) -> T {
            let conn = rusqlite::Connection::open(self.dest.path().join("PIONEER/rekordbox/exportLibrary.db")).unwrap();
            conn.pragma_update(None, "cipher", "sqlcipher").unwrap();
            conn.pragma_update(None, "legacy", 4).unwrap();
            conn.pragma_update(None, "key", rbl_onelibrary::key::passphrase().unwrap()).unwrap();
            run(&conn)
        }

        /// `(kind, in ms, colour, comment)` of every row, by time.
        fn rows(&self) -> Vec<(i64, i64, i64, String)> {
            self.sql(|conn| conn.prepare("SELECT kind, inUsec/1000, colorTableIndex, cueComment FROM cue ORDER BY inUsec").unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect())
        }
    }

    fn at(slot: u32, in_ms: u32) -> CueRef {
        CueRef { slot, in_ms, out_ms: None }
    }

    fn add(slot: u32, in_ms: u32) -> CueEdit {
        CueEdit::Add { slot, in_ms, out_ms: None, beat_loop: None }
    }

    #[test]
    fn a_saved_cue_reaches_every_list_on_the_stick_and_nothing_else() {
        for format in FORMATS {
            let s = Stick::new(cues());
            let pdb = s.dest.path().join("PIONEER/rekordbox/export.pdb");
            let (pdb_before, audio) = (std::fs::read(&pdb).unwrap(), s.dest.path().join(s.assets(format).audio.trim_start_matches('/')));
            let audio_before = std::fs::read(&audio).unwrap();
            assert!(s.edit(format, &add(5, 7000)).unwrap());

            let mut want = cues();
            want.insert(0, ExportCue { kind: 6, time_ms: 7000, ..Default::default() });
            s.assert_lists(&want);
            assert_eq!(s.anlz("DAT").beat_grid().unwrap().len(), 2, "the grid is untouched");
            assert_eq!(s.rows().iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), [(1, 1000), (0, 3000), (6, 7000)], "{format:?}");
            assert_eq!(std::fs::read(&pdb).unwrap(), pdb_before);
            assert_eq!(std::fs::read(&audio).unwrap(), audio_before);
            assert!(rbl_export::verify(s.dest.path()).is_ok());
        }
    }

    #[test]
    fn every_edit_keeps_the_files_and_the_rows_together() {
        let s = Stick::new(cues());
        let format = Format::DeviceLibrary;
        s.edit(format, &CueEdit::Slot { cue: at(1, 1000), to: 4 }).unwrap();
        s.edit(format, &CueEdit::Colour { cue: at(4, 1000), colour: Some(22) }).unwrap();
        s.edit(format, &CueEdit::Comment { cue: at(4, 1000), comment: "Break".into() }).unwrap();
        s.assert_lists(&[ExportCue { kind: 5, color_code: 22, comment: "Break".into(), ..cues()[0].clone() }, cues()[1].clone()]);
        assert_eq!(s.rows()[0], (5, 1000, 22, "Break".into()));
        s.edit(format, &CueEdit::Delete { cues: vec![CueRef { slot: 0, in_ms: 3000, out_ms: Some(4000) }] }).unwrap();
        s.edit(format, &CueEdit::Delete { cues: vec![at(4, 1000)] }).unwrap();
        s.assert_lists(&[]);
        assert_eq!(s.rows().len(), 0);
    }

    #[test]
    fn a_track_with_no_rows_is_left_without_them() {
        let s = Stick::new(cues());
        // rekordbox's own export: cues in the files, no row in the table.
        s.sql(|conn| conn.execute("DELETE FROM cue", []).unwrap());
        s.edit(Format::OneLibrary, &add(2, 7000)).unwrap();
        assert_eq!(s.anlz("EXT").cue_entries().len(), 3);
        assert_eq!(s.rows().len(), 0);
    }

    #[test]
    fn a_cue_in_a_hot_cue_bank_is_refused_and_nothing_changes() {
        let s = Stick::new(cues());
        s.sql(|conn| conn.execute("INSERT INTO hotCueBankList_cue SELECT 1, cue_id, 1 FROM cue WHERE kind = 1", []).unwrap());
        let error = s.edit(Format::DeviceLibrary, &CueEdit::Delete { cues: vec![at(1, 1000)] }).unwrap_err();
        assert!(error.message.contains("Hot Cue Bank"), "{error}");
        s.assert_lists(&cues());
        assert_eq!(s.rows().len(), 2);
        s.edit(Format::DeviceLibrary, &add(2, 7000)).unwrap();
    }

    #[test]
    fn refused_edits_leave_the_stick_as_it_was() {
        let s = Stick::new(cues());
        let format = Format::DeviceLibrary;
        let kind = |result: AppResult<bool>| result.unwrap_err().kind;
        assert_eq!(kind(apply(&s.editor, &s.assets(format), &add(2, 7000), HotCueColourType::Colorful, true)), ErrorKind::ReadOnly);
        assert_eq!(kind(s.edit(format, &add(1, 7000))), ErrorKind::Conflict);
        assert_eq!(kind(s.edit(format, &CueEdit::Delete { cues: vec![at(1, 1001)] })), ErrorKind::Conflict);
        let swapped = DeviceAssets { audio: "/Contents/other.mp3".into(), ..s.assets(format) };
        assert_eq!(kind(apply(&s.editor, &swapped, &add(2, 7000), HotCueColourType::Colorful, false)), ErrorKind::Malformed);
        assert!(!s.edit(format, &CueEdit::Add { slot: 0, in_ms: 3005, out_ms: Some(4005), beat_loop: None }).unwrap());
        s.assert_lists(&cues());
        assert_eq!(s.rows().len(), 2);
        assert!(!s.app.path().join("app").join("devices").exists());
    }

    #[test]
    fn a_file_changed_after_planning_is_not_overwritten() {
        let s = Stick::new(cues());
        let assets = s.assets(Format::DeviceLibrary);
        let dat = assets.analysis_dat().unwrap();
        let original = std::fs::read(&dat).unwrap();
        let newer = Anlz::read(&dat).unwrap().with_grid_offset(9).unwrap();
        std::fs::write(&dat, &newer).unwrap();
        let path = dat.strip_prefix(s.dest.path()).unwrap().to_path_buf();
        let write = CueWrite {
            audio: assets.audio, track: 1, rows: Vec::new(),
            files: vec![GridFile { path, original: original.clone(), replacement: original }],
        };
        write_cues(s.dest.path(), Format::DeviceLibrary, &write).unwrap_err();
        assert_eq!(std::fs::read(&dat).unwrap(), newer);
    }

    #[test]
    fn the_original_files_are_backed_up_once() {
        let s = Stick::new(cues());
        let dat = std::fs::read(s.assets(Format::DeviceLibrary).analysis_dat().unwrap()).unwrap();
        s.edit(Format::DeviceLibrary, &add(2, 7000)).unwrap();
        s.edit(Format::DeviceLibrary, &add(3, 8000)).unwrap();
        let kept: Vec<_> = crate::test_stick::tree(&s.editor.backup_dir).into_iter().filter_map(|(_, bytes)| bytes).collect();
        assert_eq!(kept.len(), 2, "the DAT and the EXT, not one of each per edit");
        assert!(kept.contains(&dat));
    }

    #[test]
    fn the_next_export_still_works_and_the_librarys_cues_win() {
        let s = Stick::new(cues());
        s.edit(Format::DeviceLibrary, &add(2, 7000)).unwrap();
        rbl_export::export(s.dest.path(), &[source_track(s.src.path(), cues())], &[]).unwrap();
        s.assert_lists(&cues());
        assert_eq!(s.rows().len(), 2);
    }

    #[test]
    fn the_wire_shape_is_a_tagged_kind() {
        let parse = |json: &str| serde_json::from_str::<StickCueEdit>(json).map(CueEdit::from).unwrap();
        assert_eq!(
            parse(r#"{"kind":"add","cue":{"slot":2,"inMs":10,"outMs":20},"beatLoop":[1,2]}"#),
            CueEdit::Add { slot: 2, in_ms: 10, out_ms: Some(20), beat_loop: Some((1, 2)) },
        );
        assert_eq!(parse(r#"{"kind":"delete","cues":[{"slot":1,"inMs":10,"outMs":null}]}"#), CueEdit::Delete { cues: vec![at(1, 10)] });
        assert_eq!(parse(r#"{"kind":"slot","cue":{"slot":1,"inMs":10,"outMs":null},"to":4}"#), CueEdit::Slot { cue: at(1, 10), to: 4 });
        assert_eq!(parse(r#"{"kind":"colour","cue":{"slot":1,"inMs":10,"outMs":null},"colour":null}"#), CueEdit::Colour { cue: at(1, 10), colour: None });
    }
}
