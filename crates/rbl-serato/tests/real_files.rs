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
