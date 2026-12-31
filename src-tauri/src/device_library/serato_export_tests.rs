#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

struct Rig { music: tempfile::TempDir, stick: tempfile::TempDir, tracks: Vec<SourceTrack> }

fn wav(path: &Path, samples: u32) {
    let size = samples * 2;
    let head = [
        &b"RIFF"[..], &(36 + size).to_le_bytes(), b"WAVEfmt ", &16_u32.to_le_bytes(), &1_u16.to_le_bytes(), &1_u16.to_le_bytes(),
        &44_100_u32.to_le_bytes(), &88_200_u32.to_le_bytes(), &2_u16.to_le_bytes(), &16_u16.to_le_bytes(), b"data", &size.to_le_bytes(),
    ].concat();
    std::fs::write(path, [head, vec![7; size as usize]].concat()).unwrap();
}

fn cue(kind: u8, time_ms: u32, loop_time_ms: Option<u32>) -> rbl_anlz::cues::ExportCue {
    rbl_anlz::cues::ExportCue { kind, time_ms, loop_time_ms, comment: format!("k{kind}"), ..Default::default() }
}

impl Rig {
    /// `a` with cues, a loop and a 128 BPM grid; `b` with nothing.
    fn new() -> Self {
        let (music, stick) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let track = |id: u64, name: &str| {
            let source_path = music.path().join(name);
            wav(&source_path, 44_100);
            SourceTrack { id, source_path, title: format!("T{id}"), artist: "AC/DC".into(), bpm_x100: 12_800, duration_sec: 1, ..Default::default() }
        };
        let (mut a, b) = (track(1, "a.wav"), track(2, "b.wav"));
        let beats: Vec<_> = (0..16_u32).map(|n| rbl_anlz::Beat { beat_number: u16::try_from(n % 4 + 1).unwrap(), tempo_x100: 12_800, time_ms: 100 + n * 46_875 / 100 }).collect();
        let mut dat = rbl_anlz::write::AnlzBuilder::new();
        dat.path("x").beat_grid(&beats);
        let at = music.path().join("ANLZ0000.DAT");
        std::fs::write(&at, dat.finish()).unwrap();
        a.analysis_source = Some(at);
        a.cues = Some(vec![cue(1, 100, None), cue(5, 200, Some(700)), cue(0, 300, None), cue(10, 400, None), cue(9, 500, None)]);
        Self { music, stick, tracks: vec![a, b] }
    }

    fn playlists() -> Vec<SourcePlaylist> {
        vec![
            SourcePlaylist { id: 5, name: "Sets".into(), folder: true, ..Default::default() },
            SourcePlaylist { id: 6, name: "Friday".into(), parent_id: 5, track_indices: vec![1, 0, 1], ..Default::default() },
        ]
    }

    fn export(&self) -> AppResult<ExportReportDto> {
        export(self.stick.path(), &self.tracks, &Self::playlists(), 9, &|| Ok(()), &|| false, &mut |_, _| {})
    }

    fn library(&self) -> library::Library { library::read(self.stick.path()).unwrap().unwrap() }

    fn copy(&self, name: &str) -> PathBuf { self.stick.path().join(FOLDER).join("AC_DC/UnknownAlbum").join(name) }
}

fn counts(r: &ExportReportDto) -> (u32, u32, u32, u32, bool) { (r.tracks_added, r.tracks_updated, r.reused, r.kept_existing, r.verified) }

#[test]
fn a_playlist_becomes_a_crate_of_tagged_copies_and_the_originals_are_untouched() {
    let rig = Rig::new();
    let before: Vec<_> = rig.tracks.iter().map(|t| std::fs::read(&t.source_path).unwrap()).collect();
    let mut locked = std::fs::metadata(&rig.tracks[0].source_path).unwrap().permissions();
    locked.set_readonly(true);
    std::fs::set_permissions(&rig.tracks[0].source_path, locked).unwrap();
    let report = rig.export().unwrap();
    assert_eq!(counts(&report), (2, 0, 0, 0, true));
    assert_eq!((report.warnings.len(), report.failed.len(), report.skipped.len()), (0, 0, 0));

    let library = rig.library();
    assert_eq!(library.crates.iter().map(|c| (c.name.as_str(), c.parent)).collect::<Vec<_>>(), [("Sets", 0), ("Friday", 1)]);
    let titles: Vec<_> = library.crates[1].tracks.iter().map(|p| library.tracks.iter().find(|t| &t.path == p).unwrap().title.as_str()).collect();
    assert_eq!(titles, ["T2", "T1"], "a track listed twice is in a crate once");

    let tags = rbl_serato::tags::read(&rig.copy("a.wav")).unwrap();
    // A, D and H; the memory cue and I have no place in Serato.
    let cues: Vec<_> = tags.cues.iter().map(|c| (c.index, c.start_ms, c.end_ms, c.name.as_str())).collect();
    assert_eq!(cues, [(0, 100, None, "k1"), (7, 500, None, "k9"), (3, 200, Some(700), "k5")]);
    assert!((tags.grid[0].bpm - 128.0).abs() < 0.05 && (tags.grid[0].seconds - 0.1).abs() < 0.001, "{:?}", tags.grid);
    assert_eq!(std::fs::read(rig.copy("b.wav")).unwrap(), before[1], "nothing to say, nothing written");
    for (track, bytes) in rig.tracks.iter().zip(before) { assert_eq!(std::fs::read(&track.source_path).unwrap(), bytes); }
}

#[test]
fn exporting_again_copies_only_what_changed() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    let again = rig.export().unwrap();
    assert_eq!((counts(&again), again.up_to_date), ((0, 0, 2, 0, true), true));
    rig.tracks[0].cues.as_mut().unwrap().push(cue(2, 900, None));
    assert_eq!(counts(&rig.export().unwrap()), (0, 1, 1, 0, true));
    assert_eq!(rbl_serato::tags::read(&rig.copy("a.wav")).unwrap().cues.len(), 4);
    assert_eq!(rig.library().tracks.len(), 2, "still listed once each");
}

#[test]
fn a_copy_edited_on_the_stick_is_never_replaced() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    let mine = [Cue { index: 5, start_ms: 42, end_ms: None, rgb: [0xCC, 0, 0], name: "Mine".into() }];
    tag_write::write(&rig.copy("a.wav"), Some(&mine), &[]).unwrap();
    rig.tracks[0].cues.as_mut().unwrap().clear();
    assert_eq!(counts(&rig.export().unwrap()), (0, 0, 2, 1, true));
    assert_eq!(rbl_serato::tags::read(&rig.copy("a.wav")).unwrap().cues, mine);
}

#[test]
fn serato_s_own_library_and_files_stay() {
    let rig = Rig::new();
    let crates = rig.stick.path().join("_Serato_/Subcrates");
    std::fs::create_dir_all(&crates).unwrap();
    std::fs::create_dir_all(rig.copy("")).unwrap();
    std::fs::write(rig.copy("a.wav"), b"someone else's").unwrap();
    let theirs = write::database(None, &[Listing { refresh: Refresh::Nothing, locked: false, track: Track { path: "mine.mp3".into(), title: "Mine".into(), ..Track::default() } }]).unwrap();
    std::fs::write(rig.stick.path().join("_Serato_/database V2"), &theirs).unwrap();
    let friday = write::new_crate(&["mine.mp3".into()]);
    std::fs::write(crates.join("Sets%%Friday.crate"), &friday).unwrap();
    assert_eq!(counts(&rig.export().unwrap()), (2, 0, 0, 0, true));
    assert_eq!(std::fs::read(rig.copy("a.wav")).unwrap(), b"someone else's");
    assert_eq!(std::fs::read(crates.join("Sets%%Friday.crate")).unwrap(), friday, "a crate of the same name is not ours");
    let library = rig.library();
    assert_eq!((library.tracks.len(), library.tracks[0].title.as_str()), (3, "Mine"));
    assert_eq!(library.crates.iter().map(|c| (c.name.as_str(), c.tracks.len())).collect::<Vec<_>>(), [("Sets", 0), ("Friday", 1), ("Friday (2)", 2)]);
    assert_eq!(std::fs::read(rig.stick.path().join("_Serato_/database V2.before-rbxport")).unwrap(), theirs);
}

#[test]
fn a_damaged_library_stops_the_export_before_anything_is_written() {
    let rig = Rig::new();
    std::fs::create_dir_all(rig.stick.path().join("_Serato_")).unwrap();
    std::fs::write(rig.stick.path().join("_Serato_/database V2"), b"otrk\0\0\0\x09x").unwrap();
    assert!(rig.export().is_err());
    // On a FAT drive macOS adds a `._` file beside each it makes.
    let names = std::fs::read_dir(rig.stick.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
    assert_eq!(names.filter(|name| !name.starts_with("._")).collect::<Vec<_>>(), ["_Serato_"]);
}

#[test]
fn a_stopped_export_leaves_no_listing_and_the_next_one_goes_on() {
    let rig = Rig::new();
    let calls = std::cell::Cell::new(0);
    let stop = || { calls.set(calls.get() + 1); if calls.get() > 1 { Err(AppError::new(ErrorKind::Cancelled, "Export cancelled.")) } else { Ok(()) } };
    assert!(export(rig.stick.path(), &rig.tracks, &Rig::playlists(), 9, &stop, &|| false, &mut |_, _| {}).is_err());
    assert!(!rig.stick.path().join("_Serato_").exists());
    assert_eq!(counts(&rig.export().unwrap()), (1, 0, 1, 0, true));
}

#[test]
fn a_missing_file_is_left_out_and_one_on_the_stick_is_listed_where_it_is() {
    let mut rig = Rig::new();
    let own = rig.stick.path().join("own.wav");
    wav(&own, 100);
    let bytes = std::fs::read(&own).unwrap();
    std::fs::remove_file(&rig.tracks[1].source_path).unwrap();
    rig.tracks[0].source_path = own.clone();
    let report = rig.export().unwrap();
    assert_eq!((report.skipped.as_slice(), report.verified), (&["T2".to_owned()][..], true));
    assert_eq!(rig.library().crates[1].tracks, ["own.wav"]);
    assert_eq!(std::fs::read(&own).unwrap(), bytes, "a file of the user's is not tagged, wherever it is");
    assert!(rig.music.path().is_dir());
}

#[test]
fn playlists_of_one_name_get_a_crate_each() {
    let rig = Rig::new();
    let mut playlists = Rig::playlists();
    playlists.push(SourcePlaylist { id: 7, track_indices: vec![0], ..playlists[1].clone() });
    for _ in 0..2 {
        export(rig.stick.path(), &rig.tracks, &playlists, 9, &|| Ok(()), &|| false, &mut |_, _| {}).unwrap();
        assert_eq!(rig.library().crates.iter().map(|c| (c.name.as_str(), c.tracks.len())).collect::<Vec<_>>(), [("Sets", 0), ("Friday", 2), ("Friday (2)", 1)]);
    }
}

fn friday(rig: &Rig) -> PathBuf { rig.stick.path().join("_Serato_/Subcrates/Sets%%Friday.crate") }

#[test]
fn exporting_with_the_music_drive_unplugged_keeps_the_crate_and_says_so() {
    let rig = Rig::new();
    rig.export().unwrap();
    let before = std::fs::read(friday(&rig)).unwrap();
    for track in &rig.tracks { std::fs::remove_file(&track.source_path).unwrap(); }
    let report = rig.export().unwrap();
    assert_eq!((report.skipped.len(), report.up_to_date, report.verified), (2, false, true));
    assert_eq!(std::fs::read(friday(&rig)).unwrap(), before);
}

#[test]
fn a_copy_replaced_just_before_a_stop_is_still_ours() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    let receipt = rig.stick.path().join(FOLDER).join(RECEIPT);
    // Each time: what the receipt says when the stick goes after the save,
    // with the old file still there and with the new one in place.
    for replaced in [false, true] {
        let old = std::fs::read(rig.copy("a.wav")).unwrap();
        rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 10;
        let was = Receipt::load(rig.stick.path()).unwrap().tracks["9:1:"].hash.clone();
        rig.export().unwrap();
        let mut stopped = Receipt::load(rig.stick.path()).unwrap();
        let copied = stopped.tracks.get_mut("9:1:").unwrap();
        (copied.size, copied.modified, copied.was) = (0, 0, Some(was));
        std::fs::write(&receipt, serde_json::to_vec(&stopped).unwrap()).unwrap();
        if !replaced { std::fs::write(rig.copy("a.wav"), old).unwrap(); }
        rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 10;
        assert_eq!(counts(&rig.export().unwrap()), (0, 1, 1, 0, true), "replaced: {replaced}");
    }
}

#[test]
fn the_receipt_names_a_copy_before_it_is_made() {
    let rig = Rig::new();
    let mut receipt = Receipt::default();
    // A folder where the copy should go stops it after the save.
    std::fs::create_dir_all(rig.stick.path().join(FOLDER)).unwrap();
    std::fs::write(rig.stick.path().join(FOLDER).join("AC_DC"), b"").unwrap();
    assert!(place(rig.stick.path(), &rig.tracks[0], "9:1:", &mut receipt, &mut Vec::new()).is_err());
    assert_eq!(Receipt::load(rig.stick.path()).unwrap().tracks["9:1:"].modified, 0);
    std::fs::remove_file(rig.stick.path().join(FOLDER).join("AC_DC")).unwrap();
    rig.export().unwrap();
    assert!(rig.copy("a.wav").is_file(), "the claimed name is used, not a numbered one");
}

#[test]
fn a_track_that_became_another_type_gets_another_file() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    let new = rig.music.path().join("a.wave");
    std::fs::rename(&rig.tracks[0].source_path, &new).unwrap();
    rig.tracks[0].source_path = new;
    assert_eq!(counts(&rig.export().unwrap()), (1, 0, 1, 0, true));
    assert!(rig.library().crates[1].tracks[1].ends_with("a.wave"));
}

#[test]
fn a_renamed_playlist_leaves_its_old_crate_to_nobody() {
    let rig = Rig::new();
    let go = |playlists: &[SourcePlaylist]| export(rig.stick.path(), &rig.tracks, playlists, 9, &|| Ok(()), &|| false, &mut |_, _| {}).unwrap();
    let list = |id: u64, name: &str, track_indices: Vec<usize>| SourcePlaylist { id, name: name.into(), track_indices, ..Default::default() };
    go(&[list(1, "\u{c9}t\u{e9}", vec![0, 1])]);
    go(&[list(1, "B", vec![0, 1]), list(2, "e\u{301}te\u{301}", vec![0])]);
    let crates: Vec<_> = rig.library().crates.into_iter().map(|c| c.tracks.len()).collect();
    assert_eq!(crates.len(), 3, "one name in another case and form still gets a file of its own");
    assert_eq!(crates.iter().sum::<usize>(), 5);
}

#[test]
fn a_damaged_crate_or_serato_opened_meanwhile_stops_it() {
    let rig = Rig::new();
    let database = rig.stick.path().join("_Serato_/database V2");
    assert!(export(rig.stick.path(), &rig.tracks, &Rig::playlists(), 9, &|| Ok(()), &|| true, &mut |_, _| {}).is_err());
    assert!(!database.exists());
    rig.export().unwrap();
    let before = std::fs::read(&database).unwrap();
    std::fs::write(friday(&rig), b"otrk\0\0\0\x09x").unwrap();
    std::fs::remove_dir_all(rig.stick.path().join(FOLDER).join("AC_DC")).unwrap();
    assert!(rig.export().is_err());
    assert_eq!(std::fs::read(&database).unwrap(), before);
    assert!(!rig.copy("a.wav").exists(), "stopped before copying");
}

#[test]
fn a_receipt_cannot_name_a_file_outside_our_folder() {
    let rig = Rig::new();
    rig.export().unwrap();
    let mut receipt = Receipt::load(rig.stick.path()).unwrap();
    receipt.tracks.get_mut("9:1:").unwrap().path = format!("{FOLDER}/../x.wav");
    receipt.crates.values_mut().for_each(|c| c.file = "../x.crate".into());
    receipt.save(rig.stick.path()).unwrap();
    let loaded = Receipt::load(rig.stick.path()).unwrap();
    assert_eq!((loaded.tracks.len(), loaded.crates.len()), (1, 0));
}

#[test]
fn tracks_alone_join_the_library_in_no_crate() {
    let rig = Rig::new();
    let export = || export(rig.stick.path(), &rig.tracks, &[], 9, &|| Ok(()), &|| false, &mut |_, _| {}).unwrap();
    assert_eq!(counts(&export()), (2, 0, 0, 0, true));
    assert_eq!(rig.library().tracks.len(), 2);
    assert_eq!(std::fs::read_dir(rig.stick.path().join(CRATES)).unwrap().count(), 0);
    let again = export();
    assert!(again.up_to_date);

    // The database there now is ours, not one that was found on the stick.
    let mut rig = rig;
    rig.tracks[0].id = 3;
    assert_eq!(rig.export().unwrap().playlists_added, 1);
    assert!(!rig.stick.path().join("_Serato_/database V2.before-rbxport").exists());
    assert_eq!(rig.library().tracks.len(), 3);
}

/// What Serato's analysis did to a copy on a real stick: its own grid, and a
/// tag of its own.
fn analyse(rig: &Rig, grid: Option<f64>) {
    let copy = rig.copy("a.wav");
    if let Some(seconds) = grid { tag_write::write(&copy, None, &[GridPoint { seconds, bpm: 127.5, beats: None }]).unwrap(); }
    let mut bytes = std::fs::read(&copy).unwrap();
    // A chunk no one else writes stands for its waveform.
    bytes.extend(b"sera\x04\0\0\0wave");
    let size = u32::try_from(bytes.len() - 8).unwrap();
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(&copy, bytes).unwrap();
}

fn analysed(rig: &Rig) -> bool { std::fs::read(rig.copy("a.wav")).unwrap().windows(12).any(|w| w == b"sera\x04\0\0\0wave") }

#[test]
fn grids_are_locked_in_the_file_and_the_library() {
    let rig = Rig::new();
    rig.export().unwrap();
    assert!(tags::read(&rig.copy("a.wav")).unwrap().locked);
    assert!(!tags::read(&rig.copy("b.wav")).unwrap().locked, "it has no grid");
    let database = std::fs::read(rig.stick.path().join("_Serato_/database V2")).unwrap();
    assert_eq!(database.windows(9).filter(|w| *w == b"bbgl\0\0\0\x01\x01").count(), 1);
}

#[test]
fn a_copy_serato_analysed_still_gets_cue_changes_and_keeps_the_analysis() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    for change in 1..4 {
        analyse(&rig, None);
        assert_eq!(counts(&rig.export().unwrap()), (0, 0, 2, 0, true), "analysed is not edited");
        assert!(rig.export().unwrap().up_to_date);
        rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += change;
        assert_eq!(counts(&rig.export().unwrap()), (0, 1, 1, 0, true));
        assert!(analysed(&rig));
        let now = tags::read(&rig.copy("a.wav")).unwrap();
        assert!(now.locked && now.cues.iter().any(|c| c.index == 0 && c.start_ms == rig.tracks[0].cues.as_ref().unwrap()[0].time_ms));
    }
    // Taking every cue away reaches it as well.
    rig.tracks[0].cues.as_mut().unwrap().clear();
    rig.export().unwrap();
    assert_eq!(tags::read(&rig.copy("a.wav")).unwrap().cues, []);
}

#[test]
fn cues_and_grid_set_in_serato_stay_each_on_its_own() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    let mine = [Cue { index: 5, start_ms: 42, end_ms: None, rgb: [0xCC, 0, 0], name: "Mine".into() }];
    let copied = std::fs::metadata(rig.copy("a.wav")).unwrap().modified().unwrap();
    tag_write::write(&rig.copy("a.wav"), Some(&mine), &[]).unwrap();
    // The size can stay the same, so only the time tells; nobody edits a copy
    // in the second it was made.
    let edited = std::fs::File::options().write(true).open(rig.copy("a.wav")).unwrap();
    edited.set_modified(copied + std::time::Duration::from_secs(10)).unwrap();
    drop(edited);
    for _ in 0..2 { assert_eq!(rig.export().unwrap().kept_existing, 1, "said each time"); }
    rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 1;
    rig.export().unwrap();
    assert_eq!(tags::read(&rig.copy("a.wav")).unwrap().cues, mine);

    let mut rig = Rig::new();
    rig.export().unwrap();
    analyse(&rig, Some(0.3));
    rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 1;
    for _ in 0..2 {
        rig.export().unwrap();
        let now = tags::read(&rig.copy("a.wav")).unwrap();
        assert!((now.grid[0].seconds - 0.3).abs() < 0.001, "a grid changed after it was locked is the user's");
        assert_eq!(now.cues.iter().filter(|c| c.start_ms == 101).count(), 1);
    }
}

fn as_version_1(rig: &Rig) {
    let mut receipt = Receipt::load(rig.stick.path()).unwrap();
    for copied in receipt.tracks.values_mut() { (copied.cues, copied.grid, copied.recipe) = (Vec::new(), Vec::new(), "version 1".into()); }
    receipt.save(rig.stick.path()).unwrap();
}

/// The grid tag with nothing locked, as Serato's analysis leaves it.
fn unlock(rig: &Rig) {
    let copy = rig.copy("a.wav");
    let there = tags::read(&copy).unwrap();
    tag_write::write_unlocked(&copy, &there.cues, &there.grid).unwrap();
    assert!(!tags::read(&copy).unwrap().locked);
}

#[test]
fn a_version_1_copy_takes_new_cues_and_keeps_a_grid_the_user_locked() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    analyse(&rig, Some(0.3));
    as_version_1(&rig);
    rig.tracks[0].cues.as_mut().unwrap().push(cue(2, 900, Some(1_400)));
    assert_eq!(rig.export().unwrap().kept_existing, 0);
    let now = tags::read(&rig.copy("a.wav")).unwrap();
    assert!(now.cues.iter().any(|c| c.end_ms == Some(1_400)), "a loop added since arrives");
    assert!((now.grid[0].seconds - 0.3).abs() < 0.001, "locked, so not Serato's analysis");
}

#[test]
fn a_grid_made_later_replaces_serato_s_guess() {
    let mut rig = Rig::new();
    let grid = rig.tracks[0].analysis_source.take();
    rig.export().unwrap();
    analyse(&rig, Some(0.3));
    unlock(&rig);
    rig.export().unwrap();
    rig.tracks[0].analysis_source = grid;
    rig.export().unwrap();
    let now = tags::read(&rig.copy("a.wav")).unwrap();
    assert!(now.locked && (now.grid[0].seconds - 0.1).abs() < 0.001, "{now:?}");
}

#[test]
fn a_copy_from_before_grids_were_locked_gets_ours_back() {
    let rig = Rig::new();
    rig.export().unwrap();
    let grid = tags::read(&rig.copy("a.wav")).unwrap().grid;
    analyse(&rig, Some(0.3));
    unlock(&rig);
    as_version_1(&rig);
    assert_eq!(rig.export().unwrap().kept_existing, 0);
    let now = tags::read(&rig.copy("a.wav")).unwrap();
    assert!(now.locked && analysed(&rig));
    assert_eq!(grid_mark(&now.grid), grid_mark(&grid));
}

#[test]
fn a_stop_while_updating_an_analysed_copy_leaves_its_cues_ours() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    analyse(&rig, None);
    rig.export().unwrap();
    for replaced in [false, true] {
        let old = std::fs::read(rig.copy("a.wav")).unwrap();
        let before = Receipt::load(rig.stick.path()).unwrap().tracks["9:1:"].clone();
        rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 10;
        rig.export().unwrap();
        let mut stopped = Receipt::load(rig.stick.path()).unwrap();
        let copied = stopped.tracks.get_mut("9:1:").unwrap();
        (copied.size, copied.modified, copied.was) = (0, 0, Some(before.hash));
        copied.cues.extend(before.cues);
        stopped.save(rig.stick.path()).unwrap();
        if !replaced { std::fs::write(rig.copy("a.wav"), old).unwrap(); }
        // The same export again finishes it.
        assert_eq!(counts(&rig.export().unwrap()), if replaced { (0, 0, 2, 0, true) } else { (0, 1, 1, 0, true) });
        let at = rig.tracks[0].cues.as_ref().unwrap()[0].time_ms;
        assert!(tags::read(&rig.copy("a.wav")).unwrap().cues.iter().any(|c| c.start_ms == at), "replaced: {replaced}");
        rig.tracks[0].cues.as_mut().unwrap()[0].time_ms += 10;
        assert_eq!(counts(&rig.export().unwrap()), (0, 1, 1, 0, true), "replaced: {replaced}");
        assert!(analysed(&rig));
    }
}

#[test]
fn a_different_recording_on_the_stick_is_left_alone() {
    let mut rig = Rig::new();
    rig.export().unwrap();
    wav(&rig.copy("a.wav"), 88_200);
    let theirs = std::fs::read(rig.copy("a.wav")).unwrap();
    rig.tracks[0].cues.as_mut().unwrap().clear();
    assert_eq!(rig.export().unwrap().kept_existing, 1);
    assert_eq!(std::fs::read(rig.copy("a.wav")).unwrap(), theirs);
}
