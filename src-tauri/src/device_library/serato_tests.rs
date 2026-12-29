#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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
