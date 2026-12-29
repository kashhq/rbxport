#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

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
        export(self.stick.path(), &self.tracks, &Self::playlists(), 9, &|| Ok(()), &mut |_, _| {})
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
    tag_write::write(&rig.copy("a.wav"), &mine, &[]).unwrap();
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
    let theirs = write::database(None, &[Listing { refresh: false, track: Track { path: "mine.mp3".into(), title: "Mine".into(), ..Track::default() } }]).unwrap();
    std::fs::write(rig.stick.path().join("_Serato_/database V2"), &theirs).unwrap();
    std::fs::write(crates.join("Sets%%Friday.crate"), write::new_crate(&["mine.mp3".into()])).unwrap();
    assert_eq!(counts(&rig.export().unwrap()), (2, 0, 0, 0, true));
    assert_eq!(std::fs::read(rig.copy("a.wav")).unwrap(), b"someone else's");
    let library = rig.library();
    assert_eq!((library.tracks.len(), library.tracks[0].title.as_str()), (3, "Mine"));
    assert_eq!(library.crates[1].tracks.last().unwrap(), "mine.mp3");
    assert_eq!(std::fs::read(rig.stick.path().join("_Serato_/database V2.before-rbxport")).unwrap(), theirs);
}

#[test]
fn a_damaged_library_stops_the_export_before_anything_is_written() {
    let rig = Rig::new();
    std::fs::create_dir_all(rig.stick.path().join("_Serato_")).unwrap();
    std::fs::write(rig.stick.path().join("_Serato_/database V2"), b"otrk\0\0\0\x09x").unwrap();
    assert!(rig.export().is_err());
    assert_eq!(std::fs::read_dir(rig.stick.path()).unwrap().count(), 1);
}

#[test]
fn a_stopped_export_leaves_no_listing_and_the_next_one_goes_on() {
    let rig = Rig::new();
    let calls = std::cell::Cell::new(0);
    let stop = || { calls.set(calls.get() + 1); if calls.get() > 1 { Err(AppError::new(ErrorKind::Cancelled, "Export cancelled.")) } else { Ok(()) } };
    assert!(export(rig.stick.path(), &rig.tracks, &Rig::playlists(), 9, &stop, &mut |_, _| {}).is_err());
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
        export(rig.stick.path(), &rig.tracks, &playlists, 9, &|| Ok(()), &mut |_, _| {}).unwrap();
        assert_eq!(rig.library().crates.iter().map(|c| (c.name.as_str(), c.tracks.len())).collect::<Vec<_>>(), [("Sets", 0), ("Friday", 2), ("Friday (2)", 1)]);
    }
}
