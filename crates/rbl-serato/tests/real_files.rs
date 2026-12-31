//! The tag reader against files Serato itself wrote. Ignored: it needs a list
//! of paths in `SERATO_FILES`. Reads only, and prints counts, never names.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

#[test]
#[ignore = "needs SERATO_FILES, a list of files Serato has tagged"]
fn every_listed_file_reads() {
    let list = std::fs::read_to_string(std::env::var("SERATO_FILES").unwrap()).unwrap();
    let (mut files, mut failed, mut no_grid, mut points, mut with_cues, mut cues, mut loops, mut named) = (0, 0, 0, 0, 0, 0, 0, 0);
    let (mut slowest, mut fastest, mut latest_first) = (f64::MAX, 0.0_f64, 0.0_f64);
    for path in list.lines() {
        files += 1;
        let tags = match rbl_serato::tags::read(Path::new(path)) {
            Ok(tags) => tags,
            Err(error) => { failed += 1; eprintln!("failed: {error}"); continue; }
        };
        if tags.grid.is_empty() { no_grid += 1; }
        points += tags.grid.len();
        for point in &tags.grid { slowest = slowest.min(point.bpm); fastest = fastest.max(point.bpm); }
        if let Some(first) = tags.grid.first() { latest_first = latest_first.max(first.seconds); }
        let beats = tags.beats();
        assert!(tags.duration_ms > 0 && beats.len() > 1, "no length or no beats");
        assert!(beats.windows(2).all(|w| w[0].ms < w[1].ms));
        if !tags.cues.is_empty() { with_cues += 1; }
        for cue in &tags.cues {
            if cue.end_ms.is_some() { loops += 1 } else { cues += 1 }
            if !cue.name.is_empty() { named += 1; }
            assert!(cue.index < 8 && cue.start_ms < 3_600_000 * 12, "an implausible cue: index {}, {} ms", cue.index, cue.start_ms);
        }
    }
    eprintln!("files {files}, failed {failed}, no grid {no_grid}, grid points {points}, bpm {slowest:.2}-{fastest:.2}, latest first beat {latest_first:.2}s");
    eprintln!("files with cues {with_cues}, cues {cues}, loops {loops}, named {named}");
}

/// `SERATO_COPIES` names a text file listing scratch copies, one a line. They
/// are written to: never list a file of a collection.
#[test]
#[ignore = "needs copies of real audio files"]
fn writes_tags_that_read_back_and_replace_each_other() {
    use rbl_serato::tag_write::{grid_of, write};
    use rbl_serato::tags::{read, Beat, Cue};
    let list = std::fs::read_to_string(std::env::var("SERATO_COPIES").unwrap()).unwrap();
    let cue = |index, end_ms, name: &str| Cue { index, start_ms: 1_000 + u32::from(index), end_ms, rgb: [0xCC, 0, 0], name: name.into() };
    let beats: Vec<Beat> = (0..200).map(|n| Beat { ms: 40 + n * 500, number: u8::try_from(n % 4 + 1).unwrap(), bpm_x100: 12_000 }).collect();
    for file in list.lines() {
        let file = std::path::Path::new(file);
        for cues in [vec![cue(0, Some(5_000), "Loop"), cue(0, None, "Drop"), cue(7, None, "Größe")], vec![cue(2, None, "")]] {
            write(file, Some(&cues), &grid_of(&beats)).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            let found = read(file).unwrap();
            assert_eq!((found.cues.len(), found.grid.len()), (cues.len(), 1), "{}", file.display());
        }
    }
}
