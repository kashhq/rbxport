#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::super::MissingFile;
use super::*;

fn record(tag: &str, data: &[u8]) -> Vec<u8> {
    [tag.as_bytes(), &u32::try_from(data.len()).unwrap().to_be_bytes(), data].concat()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// Two tracks; `Sets` only holds `Friday`; `House` holds both a track and `Deep`.
fn stick() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let crates = dir.path().join("_Serato_/Subcrates");
    std::fs::create_dir_all(&crates).unwrap();
    let track = |path: &str, title: &str, bpm: &str| record("otrk", &[record("pfil", &utf16(path)), record("tsng", &utf16(title)), record("tbpm", &utf16(bpm)), record("uadd", &1_772_841_600_u32.to_be_bytes())].concat());
    std::fs::write(dir.path().join("_Serato_/database V2"), [track("Music/a.mp3", "Alpha", "128.00"), track("Music/b.mp3", "Beta", "90")].concat()).unwrap();
    let listing = |paths: &[&str]| paths.iter().flat_map(|p| record("otrk", &record("ptrk", &utf16(p)))).collect::<Vec<u8>>();
    std::fs::write(crates.join("Sets%%Friday.crate"), listing(&["Music/b.mp3", "Music/a.mp3"])).unwrap();
    std::fs::write(crates.join("House.crate"), listing(&["Music/a.mp3"])).unwrap();
    std::fs::write(crates.join("House%%Deep.crate"), listing(&["Music/b.mp3"])).unwrap();
    dir
}

#[test]
fn the_tree_and_the_rows_are_the_crates() {
    let stick = stick();
    let libraries = with_library(stick.path(), Ok(Vec::new())).unwrap();
    let nodes: Vec<_> = libraries[0].nodes.iter().map(|n| (n.name.as_str(), n.folder, n.depth, n.count)).collect();
    assert_eq!((libraries[0].format, libraries[0].tracks), ("serato", 2));
    assert_eq!(nodes, [("House", false, 0, 1), ("Deep", false, 1, 1), ("Sets", true, 0, 1), ("Friday", false, 1, 2)]);

    let library = library::read(stick.path()).unwrap().unwrap();
    let friday = rows(stick.path(), &library, libraries[0].nodes[3].id.parse().unwrap()).unwrap();
    assert_eq!(friday.iter().map(|r| (r.id, r.position, r.title.as_str(), r.bpm_x100)).collect::<Vec<_>>(), [(2, 1, "Beta", 9_000), (1, 2, "Alpha", 12_800)]);
    assert_eq!((friday[0].path.clone(), friday[0].date_added.as_str()), (stick.path().join("Music/b.mp3"), "2026-03-07"));
    assert_eq!(rows(stick.path(), &library, 0).unwrap().len(), 2);
    assert!(rows(stick.path(), &library, 99).is_none());
}

#[test]
fn a_damaged_library_hides_only_itself() {
    let stick = stick();
    std::fs::write(stick.path().join("_Serato_/database V2"), b"otrk\0\0\0\x09x").unwrap();
    let other = || DeviceLibraryDto { format: "oneLibrary", tracks: 0, nodes: Vec::new(), logical: true, edit_revision: None };
    assert_eq!(with_library(stick.path(), Ok(vec![other()])).unwrap().len(), 1);
    assert!(with_library(stick.path(), Ok(Vec::new())).is_err());
    let blank = tempfile::tempdir().unwrap();
    assert_eq!(with_library(blank.path(), Ok(Vec::new())).unwrap().len(), 0);
}

#[test]
fn every_command_that_edits_a_stick_refuses_the_format() {
    assert!(super::super::format_from(FORMAT).is_err());
}

#[test]
fn cues_and_loops_are_read_with_their_colours_and_names() {
    let cue = |index, end_ms| rbl_serato::tags::Cue { index, start_ms: 500, end_ms, rgb: [0xCC, 0, 0x0A], name: "Drop".into() };
    let tags = rbl_serato::tags::Tags { cues: vec![cue(0, None), cue(7, None), cue(0, Some(900)), cue(8, None)], ..Default::default() };
    let found: Vec<_> = cues_of(&tags).into_iter().map(|c| (c.letter, c.position_ms, c.out_ms, c.colour.unwrap(), c.memory)).collect();
    let red = || "#CC000A".to_owned();
    assert_eq!(found, [("A".into(), 500, 0, red(), false), ("H".into(), 500, 0, red(), false), ("B".into(), 500, 900, red(), false)]);
}

#[test]
fn only_a_plain_file_on_the_stick_is_opened() {
    let stick = stick();
    std::fs::create_dir(stick.path().join("Music")).unwrap();
    let file = stick.path().join("Music/a.mp3");
    std::fs::write(&file, b"x").unwrap();
    let id = |path: &Path| rbl_index::folder::loose_id(path);
    assert_eq!(file_of(stick.path(), &id(&file)), Some(file));
    assert_eq!(file_of(stick.path(), &id(&stick.path().join("Music/../../outside.mp3"))), None);
    assert_eq!(file_of(stick.path(), "12345"), None);
}

/// Mono 16-bit WAV, a tone for `secs` seconds.
fn wav(path: &Path, secs: u32) {
    let rate = 44_100_u32;
    let samples: Vec<u8> = (0..rate * secs).flat_map(|n| (if n / 50 % 2 == 0 { 12_000_i16 } else { -12_000 }).to_le_bytes()).collect();
    let size = u32::try_from(samples.len()).unwrap();
    let head = [
        &b"RIFF"[..], &(36 + size).to_le_bytes(), b"WAVEfmt ", &16_u32.to_le_bytes(), &1_u16.to_le_bytes(), &1_u16.to_le_bytes(),
        &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2_u16.to_le_bytes(), &16_u16.to_le_bytes(), b"data", &size.to_le_bytes(),
    ].concat();
    std::fs::write(path, [head, samples].concat()).unwrap();
}

#[test]
fn a_waveform_covers_the_file_and_is_served_by_the_deck_s_own_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.wav");
    wav(&file, 4);
    let whole = waveform(&file, |_| true).unwrap().unwrap();
    // 150 columns a second, as the detail view reads them.
    assert!((590..=610).contains(&whole.columns.len()), "{}", whole.columns.len());
    for kind in ["bandsDetail", "bands"] {
        assert!(crate::commands::drawing_bytes(&whole, kind, None, None).iter().any(|&b| b > 0), "{kind}");
    }
    assert!(waveform(&dir.path().join("missing.wav"), |_| true).is_err());
}

#[test]
fn a_waveform_stops_when_its_track_leaves_the_deck() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("long.wav");
    // Long enough to pass the drawing interval in any build.
    wav(&file, 240);
    let asked = std::cell::Cell::new(0);
    let stopped = waveform(&file, |_| { asked.set(asked.get() + 1); false }).unwrap();
    assert_eq!((stopped.is_none(), asked.get()), (true, 1));
}

#[test]
fn loops_go_to_pads_that_can_be_pressed() {
    let cue = |index, end_ms| rbl_serato::tags::Cue { index, start_ms: 500, end_ms, rgb: [0; 3], name: String::new() };
    let letters = |cues: Vec<rbl_serato::tags::Cue>| cues_of(&rbl_serato::tags::Tags { cues, ..Default::default() }).into_iter().map(|c| c.letter).collect::<String>();
    // The loop on 1 gives way to the cue there, and never takes 4 from the loop that owns it.
    assert_eq!(letters(vec![cue(0, Some(900)), cue(0, None), cue(1, None), cue(2, None), cue(3, Some(900))]), "EABCD");
    let full: Vec<_> = (0..8).map(|n| cue(n, None)).chain([cue(2, Some(900))]).collect();
    assert_eq!(letters(full), "ABCDEFGHK");
}

/// An ID3 tag holding what Serato writes: a cue on 1 and one on 3, a loop on
/// 1, and with `grid` a 120 BPM grid from half a second in.
fn serato_id3(grid: bool) -> Vec<u8> {
    use base64::Engine;
    let entry = |kind: &str, data: &[u8]| [kind.as_bytes(), &[0], &u32::try_from(data.len()).unwrap().to_be_bytes(), data].concat();
    let cue = |index: u8, ms: u32, name: &str| entry("CUE", &[&[0, index][..], &ms.to_be_bytes(), &[0, 0xCC, 0, 0, 0, 0], name.as_bytes(), &[0]].concat());
    let held = entry("LOOP", &[&[0, 0][..], &1_000_u32.to_be_bytes(), &3_000_u32.to_be_bytes(), &[0xFF; 4], &[0, 0x27, 0xAA, 0xE1, 0, 0, 0]].concat());
    let plain = [&[1, 1][..], &cue(0, 500, "Drop"), &cue(2, 2_500, ""), &held, &[0]].concat();
    let markers = [&[1, 1][..], base64::engine::general_purpose::STANDARD_NO_PAD.encode(plain).as_bytes(), &[0]].concat();
    let beatgrid = [&[1, 0, 0, 0, 0, 1][..], &0.5_f32.to_be_bytes(), &120.0_f32.to_be_bytes(), &[0]].concat();
    let geob = |name: &str, content: &[u8]| {
        let body = [&b"\0application/octet-stream\0\0"[..], name.as_bytes(), &[0], content].concat();
        [&b"GEOB"[..], &u32::try_from(body.len()).unwrap().to_be_bytes(), &[0, 0], &body].concat()
    };
    let mut frames = geob("Serato Markers2", &markers);
    if grid { frames.extend(geob("Serato BeatGrid", &beatgrid)); }
    let size = u32::try_from(frames.len()).unwrap();
    let synchsafe = [21, 14, 7, 0].map(|shift| u8::try_from(size >> shift & 0x7F).unwrap());
    [&b"ID3\x03\0\0"[..], &synchsafe, &frames].concat()
}

/// A tagged WAV of `secs` seconds.
fn tagged_wav(path: &Path, secs: u32, grid: bool) {
    wav(path, secs);
    let mut bytes = std::fs::read(path).unwrap();
    let mut tag = serato_id3(grid);
    if tag.len() % 2 == 1 { tag.push(0); }
    bytes.extend([&b"id3 "[..], &u32::try_from(tag.len()).unwrap().to_le_bytes(), &tag].concat());
    let size = u32::try_from(bytes.len() - 8).unwrap();
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}

/// A collection with the key Fm, and a stick whose crate `Friday` lists one
/// WAV Serato gridded and one it did not.
struct Import {
    dir: tempfile::TempDir,
    stick: tempfile::TempDir,
    music: tempfile::TempDir,
    location: rbl_db::LibraryLocation,
}

impl Import {
    fn new() -> Self {
        let (dir, stick, music) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let location = rbl_db::fixture::build(dir.path(), rbl_db::fixture::Shape::default()).unwrap();
        rbl_db::Library::open(location.clone(), rbl_db::OpenMode::ReadWrite).unwrap().connection()
            .execute("INSERT INTO djmdKey (ID, ScaleName, Seq, created_at, updated_at) VALUES ('12', 'Fm', 7, '2026-01-01', '2026-01-01')", []).unwrap();
        std::fs::create_dir_all(stick.path().join("_Serato_/Subcrates")).unwrap();
        std::fs::create_dir(stick.path().join("Music")).unwrap();
        tagged_wav(&stick.path().join("Music/a.wav"), 6, true);
        tagged_wav(&stick.path().join("Music/b.wav"), 20, false);
        let track = |path: &str| record("otrk", &[record("pfil", &utf16(path)), record("tkey", &utf16("Fm")), record("tbpm", &utf16("90.00"))].concat());
        std::fs::write(stick.path().join("_Serato_/database V2"), [track("Music/a.wav"), track("Music/b.wav")].concat()).unwrap();
        let listing: Vec<u8> = ["Music/a.wav", "Music/b.wav"].iter().flat_map(|p| record("otrk", &record("ptrk", &utf16(p)))).collect();
        std::fs::write(stick.path().join("_Serato_/Subcrates/Sets%%Friday.crate"), listing).unwrap();
        Self { dir, stick, music, location }
    }

    fn state(&self) -> AppState {
        let db = self.db();
        let (library, _) = rbl_index::load(&db).unwrap();
        let state = AppState::with_backups(self.dir.path().join("backups"));
        state.set_library(library, false, db.schema().db_version, 0, self.location.clone());
        state
    }

    fn db(&self) -> rbl_db::Library {
        rbl_db::Library::open(self.location.clone(), rbl_db::OpenMode::ReadOnly).unwrap()
    }

    fn crate_id(&self, name: &str) -> u32 {
        library::read(self.stick.path()).unwrap().unwrap().crates.iter().find(|c| c.name == name).unwrap().id
    }

    /// The import command's own steps, stopping before the analysis.
    fn copy(&self, state: &AppState) -> (ImportPlan, rbl_db::write::ImportedPlaylist, Vec<(PathBuf, MissingFile)>) {
        let plan = read_plan(state, self.stick.path(), self.crate_id("Friday")).unwrap();
        let destination = rbl_export::device_import::destination(self.music.path());
        let (entries, _, carried) = super::super::copy_missing(&plan, &plan.copies(), &destination).unwrap();
        let proofs = super::super::device_analysis_proofs(&plan, &carried);
        let made = state.write(|w| super::super::write_device_playlist(w, state.backup_dir(), &plan.name, &entries, proofs)).unwrap();
        (plan, made, carried)
    }

    fn carry(&self, state: &AppState, (plan, made, carried): &(ImportPlan, rbl_db::write::ImportedPlaylist, Vec<(PathBuf, MissingFile)>)) -> (usize, usize) {
        super::super::carry_imported_analysis(state, self.stick.path(), &made.added, &made.reused, carried, Some(&plan.owner))
    }

    fn cues(&self, content: &str) -> Vec<(i64, Option<i64>, i64, String)> {
        let db = self.db();
        let mut found = db.connection().prepare("SELECT InMsec, OutMsec, Kind, Comment FROM djmdCue WHERE ContentID = ?1 AND rb_local_deleted = 0 ORDER BY Kind").unwrap();
        found.query_map([content], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
    }
}

/// Every file under `dir` with its bytes.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { found.extend(contents(&path)); } else { found.push((path.clone(), std::fs::read(&path).unwrap())); }
    }
    found.sort();
    found
}

#[test]
fn an_imported_crate_brings_cues_loops_grid_key_and_waveforms() {
    let import = Import::new();
    let before = contents(import.stick.path());
    let state = import.state();
    let copied = import.copy(&state);
    assert_eq!((copied.1.name.as_str(), copied.1.tracks, copied.1.added.len()), ("Friday", 2, 2));
    assert_eq!(import.carry(&state, &copied), (2, 0));

    let content = |name: &str| copied.1.added.iter().find(|(_, copy)| copy.ends_with(name)).unwrap().0.clone();
    let (gridded, plain) = (content("a.wav"), content("b.wav"));
    // Kinds 1 to 3 are A to C. The loop on 1 moved to B, the first free pad.
    let cues = [(500, None, 1, "Drop".to_owned()), (1_000, Some(3_000), 2, String::new()), (2_500, None, 3, String::new())];
    assert_eq!((import.cues(&gridded), import.cues(&plain)), (cues.to_vec(), cues.to_vec()));

    let db = import.db();
    let row = |id: &str| -> (u32, String, i64, String) {
        db.connection().query_row("SELECT BPM, KeyID, Analysed, AnalysisDataPath FROM djmdContent WHERE ID = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap()
    };
    let (bpm, key, analysed, path) = row(&gridded);
    // The grid's tempo, not the 90 the library lists.
    assert_eq!((bpm, key.as_str(), analysed), (12_000, "12", rbl_db::write::ANALYSED_FULL));
    let dat = rbl_anlz::resolve(&import.location.share_root, &path).unwrap();
    let read = |extension: &str| rbl_anlz::Anlz::read(&rbl_anlz::sibling(&dat, extension)).unwrap();
    let grid = rbl_anlz::Anlz::read(&dat).unwrap().beat_grid().unwrap();
    assert_eq!(grid.iter().take(3).map(|b| (b.time_ms, b.beat_number, b.tempo_x100)).collect::<Vec<_>>(), [(0, 4, 12_000), (500, 1, 12_000), (1_000, 2, 12_000)]);
    for (extension, section) in [("EXT", b"PWV3"), ("EXT", b"PWV5"), ("2EX", b"PWV7")] {
        assert!(read(extension).section(section).is_some_and(|s| s.payload.len() > 800), "{extension}");
    }
    // Nothing on the stick changed, and nothing is left to retry.
    assert_eq!(contents(import.stick.path()), before);
    let again = import.copy(&state);
    assert_eq!((again.1.added.len(), import.carry(&state, &again)), (0, (0, 0)));
}

#[test]
fn a_second_import_finishes_the_analysis_and_keeps_what_was_edited_since() {
    let import = Import::new();
    let state = import.state();
    // The app closed after the copies and before their analysis.
    let first = import.copy(&state);
    let second = import.copy(&state);
    assert_eq!((second.1.added.len(), second.1.reused.len()), (0, 2));
    assert_eq!(import.carry(&state, &second), (2, 0));

    let track = &first.1.added[0].0;
    rbl_db::Library::open(import.location.clone(), rbl_db::OpenMode::ReadWrite).unwrap().connection()
        .execute("UPDATE djmdCue SET Comment = 'mine' WHERE ContentID = ?1", [track]).unwrap();
    let edited = import.cues(track);
    let third = import.copy(&state);
    assert_eq!(import.carry(&state, &third), (0, 0));
    assert_eq!(import.cues(track), edited);
}

/// Runs as an analysis does, on a deck load or from the menu.
fn finish(state: &AppState, (content, copy): &(String, PathBuf)) -> Option<AnalysisResultDto> {
    finish_import(state, content, copy, std::time::Instant::now()).unwrap()
}

#[test]
fn analysing_a_half_imported_track_finishes_its_import_without_the_stick() {
    let import = Import::new();
    let state = import.state();
    let copied = import.copy(&state);
    let gridded = copied.1.added.iter().find(|(_, copy)| copy.ends_with("a.wav")).unwrap();
    std::fs::remove_dir_all(import.stick.path().join("Music")).unwrap();
    let done = finish(&state, gridded).unwrap();
    assert_eq!((done.bpm_x100, done.key.as_str(), i64::from(done.analysed), done.beats, done.added_first_beat_cue), (12_000, "Fm", rbl_db::write::ANALYSED_FULL, 13, true));
    assert_eq!(import.cues(&gridded.0).len(), 3);
    // Only once: from here an analysis is an ordinary one.
    assert!(finish(&state, gridded).is_none());
}

/// Through the command a deck load sends, in an app opened after the quit.
#[test]
fn the_analyse_command_finishes_an_interrupted_import_first() {
    use tauri::Manager;
    let import = Import::new();
    let copied = import.copy(&import.state());
    let gridded = &copied.1.added.iter().find(|(_, copy)| copy.ends_with("a.wav")).unwrap().0;
    let app = tauri::test::mock_app();
    app.manage(Arc::new(import.state()));
    app.manage(Arc::new(crate::grid::GridEditor::at(&import.dir.path().join("grids"))));
    let analyse = || tauri::async_runtime::block_on(crate::analysis::analyse_track(
        app.handle().clone(), app.state(), app.state(), gridded.clone(), None, None, None, None, None,
    )).unwrap();
    assert_eq!(analyse().bpm_x100, 12_000);
    assert_eq!(import.cues(gridded).len(), 3);
    // Asked for again, the user gets our own analysis, and keeps the cues.
    assert!(analyse().peak > 0.0);
    assert_eq!(import.cues(gridded).len(), 3);
}

#[test]
fn a_half_imported_track_changed_since_gets_an_ordinary_analysis() {
    let import = Import::new();
    let state = import.state();
    let copied = import.copy(&state);
    let [retagged, edited] = &copied.1.added[..] else { panic!("two tracks") };
    tagged_wav(&retagged.1, 7, true);
    rbl_db::Library::open(import.location.clone(), rbl_db::OpenMode::ReadWrite).unwrap().connection()
        .execute("UPDATE djmdContent SET BPM = 11100 WHERE ID = ?1", [&edited.0]).unwrap();
    for track in [retagged, edited] {
        assert!(finish(&state, track).is_none());
        assert_eq!(import.cues(&track.0), []);
    }
}

#[test]
fn a_retry_works_after_serato_renumbered_its_tracks() {
    let import = Import::new();
    let state = import.state();
    import.copy(&state);
    let database = import.stick.path().join("_Serato_/database V2");
    let first = record("otrk", &record("pfil", &utf16("Music/new.wav")));
    std::fs::write(&database, [first, std::fs::read(&database).unwrap()].concat()).unwrap();
    let second = import.copy(&state);
    assert_eq!(import.carry(&state, &second), (2, 0));
}

#[test]
fn two_cues_with_one_number_take_one_pad() {
    let cue = |start_ms| rbl_serato::tags::Cue { index: 0, start_ms, end_ms: None, rgb: [0; 3], name: String::new() };
    let tags = rbl_serato::tags::Tags { cues: vec![cue(100), cue(200)], ..Default::default() };
    assert_eq!(cue_entries(&tags).iter().map(|c| (c.hot_cue, c.time_ms)).collect::<Vec<_>>(), [(1, 100)]);
}

#[test]
fn a_crate_folder_or_a_missing_crate_is_not_imported() {
    let import = Import::new();
    let state = import.state();
    for id in [import.crate_id("Sets"), 0, 99] { assert!(read_plan(&state, import.stick.path(), id).is_err(), "{id}"); }
}

#[test]
fn colours_become_the_nearest_a_player_shows_and_never_none() {
    for (index, rgb) in rbl_anlz::MEASURED_CUE_COLOURS.iter().filter(|(index, _)| !matches!(index, 0 | 63)) {
        assert_eq!(rbl_anlz::cue_colour(nearest_colour(*rgb)), Some(*rgb), "{index}");
    }
    assert!(!matches!(nearest_colour([0; 3]), 0 | 63));
}

/// `SERATO_FILES` names a text file listing real tagged files, one a line.
/// They are only read.
#[test]
#[ignore = "needs files tagged by Serato"]
#[allow(clippy::print_stdout, reason = "run by hand, for its timings")]
fn real_files_get_their_analysis() {
    let list = std::fs::read_to_string(std::env::var("SERATO_FILES").unwrap()).unwrap();
    let files: Vec<&str> = list.lines().step_by(25).collect();
    assert_ne!(files.len(), 0);
    for file in files {
        let file = Path::new(file);
        let started = std::time::Instant::now();
        let made = prepare_analysis("1", file, 0, "").unwrap();
        let tags = rbl_serato::tags::read(file).unwrap();
        let dat = rbl_anlz::parse(&made.files[0].1).unwrap();
        let grid = dat.beat_grid().unwrap();
        let ext = rbl_anlz::parse(&made.files[1].1).unwrap();
        let columns = ext.section(b"PWV3").unwrap().payload.len();
        println!("{} beats, bpm {}, {} cues, {columns} columns for {} ms, took {:?}", grid.len(), made.bpm, made.cues.len(), tags.duration_ms, started.elapsed());
        assert_eq!((grid.len(), made.cues.len()), (tags.beats().len(), tags.cues.iter().filter(|c| c.index < 8).count()));
        // 150 columns a second, within a second of the file's length.
        assert!(columns.abs_diff(tags.duration_ms as usize * 150 / 1_000) < 150);
    }
}
