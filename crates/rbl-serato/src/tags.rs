//! What Serato keeps in the audio file itself: `Serato Markers2` (cues and
//! loops) and `Serato BeatGrid`.
//!
//! Containers: an ID3 `GEOB` frame in MP3, WAV and AIFF; a base64 comment in
//! FLAC and atom in M4A, which wrap the same frame's content. The older
//! `Serato Markers_` is not read: Serato DJ Pro 4.0.7 writes it beside the
//! newer one when a cue is set [OBS], and it holds no names.

use std::path::Path;

use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::AudioFile;
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, FrameFlags, GeneralEncapsulatedObject, Id3v2Tag};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{AtomData, AtomIdent, Mp4File};
use lofty::mpeg::MpegFile;

use crate::Result;

pub(crate) const MARKERS: &str = "Serato Markers2";
pub(crate) const GRID: &str = "Serato BeatGrid";
/// The entry in the cue tag that locks the grid.
pub(crate) const BPM_LOCK: &[u8] = b"BPMLOCK";

/// A hot cue or saved loop. Serato has eight of each, numbered from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub index: u8,
    pub start_ms: u32,
    /// `Some` for a saved loop.
    pub end_ms: Option<u32>,
    /// As stored. Serato shows some of these in other colours.
    pub rgb: [u8; 3],
    pub name: String,
}

/// A point the grid is pinned to, and the tempo from there on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridPoint {
    pub seconds: f64,
    pub bpm: f64,
    /// Beats until the next point; `None` for the last, which runs on.
    pub beats: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub cues: Vec<Cue>,
    pub grid: Vec<GridPoint>,
    /// Serato's analysis leaves a locked grid alone.
    pub locked: bool,
    /// The file's own length, 0 when it does not say.
    pub duration_ms: u32,
}

/// One beat of a written-out grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beat {
    pub ms: u32,
    /// 1 to 4; 1 is the bar's first.
    pub number: u8,
    pub bpm_x100: u16,
}

impl Tags {
    /// The grid as every beat from the start of the file to its end. Serato
    /// stores only the points it is pinned to; each is taken as the first
    /// beat of a bar [ASSUME: Serato calls them downbeat markers].
    pub fn beats(&self) -> Vec<Beat> {
        /// For a file that does not say how long it is.
        const UNKNOWN_LENGTH_MS: u32 = 30 * 60 * 1000;
        /// Bounds the list for a damaged file that claims to last for weeks.
        const LONGEST_MS: u32 = 24 * 60 * 60 * 1000;
        let end = f64::from(if self.duration_ms == 0 { UNKNOWN_LENGTH_MS } else { self.duration_ms.min(LONGEST_MS) });
        let mut beats = Vec::new();
        let mut push = |ms: f64, number: usize, bpm: f64| {
            if (0.0..=end).contains(&ms) {
                // In range by the check above, the parser's tempo limit, and `% 4`.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                beats.push(Beat { ms: ms.round() as u32, number: (number % 4 + 1) as u8, bpm_x100: (bpm * 100.0).round().min(f64::from(u16::MAX)) as u16 });
            }
        };
        // Back from the first point, which may be well into the track.
        if let Some(first) = self.grid.first() {
            let step = 60_000.0 / first.bpm;
            let mut at = first.seconds * 1000.0 - step;
            let mut number = 3;
            while at >= 0.0 {
                push(at, number, first.bpm);
                at -= step;
                number = (number + 3) % 4;
            }
        }
        for point in &self.grid {
            let step = 60_000.0 / point.bpm;
            let mut ms = point.seconds * 1000.0;
            let mut number = 0;
            while ms <= end && point.beats.is_none_or(|beats| number < beats as usize) {
                push(ms, number, point.bpm);
                number += 1;
                // From the point each time, so rounding does not add up.
                #[allow(clippy::cast_precision_loss)]
                { ms = point.seconds * 1000.0 + step * number as f64; }
            }
        }
        beats.sort_by_key(|beat| beat.ms);
        beats.dedup_by_key(|beat| beat.ms);
        beats
    }
}

/// Reads an audio file's Serato tags. A format Serato does not tag, or a
/// file it never touched, answers with none.
pub fn read(path: &Path) -> Result<Tags> {
    let ((markers, grid), duration_ms) = raw(path)?;
    let entries = markers.as_deref().map(entries).unwrap_or_default();
    Ok(Tags {
        cues: cues_in(&entries),
        grid: grid.as_deref().map(parse_grid).unwrap_or_default(),
        locked: entries.iter().any(|(kind, data)| kind == BPM_LOCK && data.first().is_some_and(|&b| b != 0)),
        duration_ms,
    })
}

/// The tags' content, and the file's length in ms.
pub(crate) fn raw(path: &Path) -> Result<(Raw, u32)> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !matches!(extension.as_str(), "mp3" | "wav" | "aif" | "aiff" | "flac" | "m4a" | "mp4") { return Ok(((None, None), 0)); }
    let mut file = std::io::BufReader::new(std::fs::File::open(path)?);
    let options = ParseOptions::new().read_cover_art(false).parsing_mode(ParsingMode::Relaxed);
    let (markers, grid, length) = match extension.as_str() {
        "mp3" => {
            let file = MpegFile::read_from(&mut file, options)?;
            let (markers, grid) = id3(file.id3v2());
            (markers, grid, file.properties().duration())
        }
        "wav" => {
            let file = WavFile::read_from(&mut file, options)?;
            let (markers, grid) = id3(file.id3v2());
            (markers, grid, file.properties().duration())
        }
        "aif" | "aiff" => {
            let file = AiffFile::read_from(&mut file, options)?;
            let (markers, grid) = id3(file.id3v2());
            (markers, grid, file.properties().duration())
        }
        "flac" => {
            let file = FlacFile::read_from(&mut file, options)?;
            let of = |key: &str| file.vorbis_comments().and_then(|tag| tag.get(key)).and_then(|text| unwrap(text.as_bytes()));
            (of("SERATO_MARKERS_V2"), of("SERATO_BEATGRID"), file.properties().duration())
        }
        _ => {
            let file = Mp4File::read_from(&mut file, options)?;
            let of = |name: &'static str| {
                let ident = AtomIdent::Freeform { mean: "com.serato.dj".into(), name: name.into() };
                file.ilst()?.get(&ident)?.data().find_map(|data| match data {
                    AtomData::UTF8(text) => unwrap(text.as_bytes()),
                    AtomData::Unknown { data, .. } => unwrap(data),
                    _ => None,
                })
            };
            (of("markersv2"), of("beatgrid"), file.properties().duration())
        }
    };
    Ok(((markers, grid), u32::try_from(length.as_millis()).unwrap_or(0)))
}

/// The content of the cue tag and of the grid tag.
pub(crate) type Raw = (Option<Vec<u8>>, Option<Vec<u8>>);

fn id3(tag: Option<&Id3v2Tag>) -> Raw {
    let mut found: Raw = (None, None);
    for frame in tag.into_iter().flat_map(IntoIterator::into_iter) {
        // lofty leaves GEOB frames as bytes.
        let Frame::Binary(raw) = frame else { continue };
        if frame.id_str() != "GEOB" { continue; }
        let Ok(object) = GeneralEncapsulatedObject::parse(&raw.data, FrameFlags::default()) else { continue };
        match object.descriptor.as_deref() {
            Some(MARKERS) => found.0 = Some(object.data),
            Some(GRID) => found.1 = Some(object.data),
            _ => {}
        }
    }
    found
}

/// Base64 the way Serato writes it: line feeds inside, no padding, and at
/// times one character too many, which holds no whole byte.
fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut kept: Vec<u8> = text.iter().copied().take_while(|&b| b != 0).filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    if kept.len() % 4 == 1 { kept.pop(); }
    let config = GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true);
    GeneralPurpose::new(&STANDARD, config).decode(kept).ok()
}

/// The frame content inside a FLAC comment or M4A atom: a MIME type, an empty
/// file name and the frame's name, each NUL-terminated, then the content.
fn unwrap(text: &[u8]) -> Option<Vec<u8>> {
    let decoded = decode(text)?;
    let mut parts = decoded.splitn(4, |&b| b == 0);
    let (_mime, _file, _name) = (parts.next()?, parts.next()?, parts.next()?);
    parts.next().map(<[u8]>::to_vec)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or_default()
}

/// `Serato Markers2`: `01 01`, then base64 of `01 01` and entries, each a
/// NUL-terminated type, a u32 length and that many bytes. An empty type ends
/// the list, as does one that does not fit.
pub(crate) fn entries(content: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let Some(decoded) = content.strip_prefix(&[1, 1]).and_then(decode) else { return Vec::new() };
    let Some(mut rest) = decoded.strip_prefix(&[1, 1]) else { return Vec::new() };
    let mut entries = Vec::new();
    loop {
        let kind = until_nul(rest);
        if kind.is_empty() { break; }
        let at = kind.len() + 1;
        let Some(length) = be32(rest, at) else { break };
        let Some(data) = (at + 4).checked_add(length as usize).and_then(|end| rest.get(at + 4..end)) else { break };
        entries.push((kind.to_vec(), data.to_vec()));
        rest = &rest[at + 4 + data.len()..];
    }
    entries
}

fn cues_in(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<Cue> {
    entries.iter().filter_map(|(kind, data)| match kind.as_slice() { b"CUE" => cue(data), b"LOOP" => saved_loop(data), _ => None }).collect()
}

fn cue(data: &[u8]) -> Option<Cue> {
    let rgb = data.get(7..10)?;
    Some(Cue {
        index: *data.get(1)?, start_ms: be32(data, 2)?, end_ms: None, rgb: [rgb[0], rgb[1], rgb[2]],
        name: String::from_utf8_lossy(until_nul(data.get(12..)?)).into_owned(),
    })
}

fn saved_loop(data: &[u8]) -> Option<Cue> {
    let (start_ms, end_ms) = (be32(data, 2)?, be32(data, 6)?);
    let rgb = data.get(15..18)?;
    (end_ms > start_ms).then(|| Cue {
        index: data[1], start_ms, end_ms: Some(end_ms), rgb: [rgb[0], rgb[1], rgb[2]],
        name: data.get(20..).map(|name| String::from_utf8_lossy(until_nul(name)).into_owned()).unwrap_or_default(),
    })
}

/// `Serato BeatGrid`: `01 00`, a u32 count, then that many 8-byte markers. All
/// but the last are a position and the beats to the next; the last is a
/// position and a tempo. A grid that does not add up is no grid.
fn parse_grid(content: &[u8]) -> Vec<GridPoint> {
    let read = || -> Option<Vec<GridPoint>> {
        let body = content.strip_prefix(&[1, 0])?;
        let count = be32(body, 0)? as usize;
        let markers = body.get(4..4_usize.checked_add(count.checked_mul(8)?)?)?;
        let at = |n: usize| Some((f64::from(f32::from_bits(be32(markers, n * 8)?)), be32(markers, n * 8 + 4)?));
        let mut points = Vec::with_capacity(count);
        for n in 0..count {
            let (seconds, value) = at(n)?;
            let (bpm, beats) = if n + 1 == count { (f64::from(f32::from_bits(value)), None) } else {
                (f64::from(value) * 60.0 / (at(n + 1)?.0 - seconds), Some(value))
            };
            // Bounds a damaged tag, so writing the beats out always ends soon.
            if !(-3_600.0..=36_000.0).contains(&seconds) || !(1.0..=999.0).contains(&bpm) { return None; }
            points.push(GridPoint { seconds, bpm, beats });
        }
        Some(points)
    };
    read().unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn parse_markers(content: &[u8]) -> Vec<Cue> { cues_in(&entries(content)) }

    fn entry(kind: &str, data: &[u8]) -> Vec<u8> {
        [kind.as_bytes(), &[0], &u32::try_from(data.len()).unwrap().to_be_bytes(), data].concat()
    }

    /// Wraps entries as Serato does: 72 characters a line, no padding, NULs after.
    fn markers(entries: &[Vec<u8>]) -> Vec<u8> {
        let plain = [vec![1, 1], entries.concat(), vec![0]].concat();
        let text = base64::engine::general_purpose::STANDARD_NO_PAD.encode(plain);
        let lines = text.as_bytes().chunks(72).collect::<Vec<_>>().join(&b'\n');
        [vec![1, 1], lines, vec![0; 40]].concat()
    }

    #[test]
    fn reads_cues_and_loops_and_skips_what_it_does_not_know() {
        let mut cue = vec![0, 2, 0, 0, 8, 0x26, 0, 0xCC, 0, 0, 0, 0];
        cue.extend("Größe\0".as_bytes());
        let mut held = vec![0, 1, 0, 0, 0, 100, 0, 0, 1, 0, 255, 255, 255, 255, 0, 0x27, 0xAA, 0xE1, 0, 1];
        held.extend(b"Loop\0");
        let content = markers(&[entry("COLOR", &[0, 255, 255, 255]), entry("CUE", &cue), entry("FLIP", &[9; 90]), entry("LOOP", &held), entry("BPMLOCK", &[0])]);
        assert_eq!(parse_markers(&content), [
            Cue { index: 2, start_ms: 2086, end_ms: None, rgb: [0xCC, 0, 0], name: "Größe".into() },
            Cue { index: 1, start_ms: 100, end_ms: Some(256), rgb: [0x27, 0xAA, 0xE1], name: "Loop".into() },
        ]);
    }

    #[test]
    fn a_cut_or_foreign_marker_tag_gives_what_is_whole() {
        let cue = [0, 0, 0, 0, 0, 1, 0, 1, 2, 3, 0, 0, 0];
        let mut plain = [vec![1, 1], entry("CUE", &cue), entry("CUE", &cue)].concat();
        plain.truncate(plain.len() - 4);
        let content = [vec![1, 1], base64::engine::general_purpose::STANDARD_NO_PAD.encode(plain).into_bytes()].concat();
        assert_eq!(parse_markers(&content).len(), 1);
        for junk in [&b""[..], b"\x01\x01", b"\x02\x05\0\0", b"\x01\x01!!!!"] { assert_eq!(parse_markers(junk), []); }
    }

    #[test]
    fn reads_the_documented_grid_and_one_with_two_points() {
        // docs: serato-tags `serato_beatgrid.md`.
        let one = [1, 0, 0, 0, 0, 1, 0x3E, 0x9C, 0x28, 0x38, 0x42, 0xE6, 0, 0, 0x37];
        let grid = parse_grid(&one);
        assert_eq!(grid.len(), 1);
        assert!((grid[0].seconds - 0.305).abs() < 0.001 && (grid[0].bpm - 115.0).abs() < 1e-9);
        let mut two = vec![1, 0, 0, 0, 0, 2];
        for word in [1.0_f32.to_bits(), 8, 5.0_f32.to_bits(), 126.0_f32.to_bits()] { two.extend(word.to_be_bytes()); }
        let points = parse_grid(&two);
        assert_eq!(points, [GridPoint { seconds: 1.0, bpm: 120.0, beats: Some(8) }, GridPoint { seconds: 5.0, bpm: 126.0, beats: None }]);
        assert_eq!(parse_grid(&two[..two.len() - 1]), []);
        assert_eq!(parse_grid(&[1, 0, 255, 255, 255, 255]), []);
    }

    #[test]
    fn writes_out_every_beat_both_ways_from_the_points() {
        let tags = Tags { cues: vec![], locked: false, duration_ms: 6_000, grid: vec![
            GridPoint { seconds: 1.2, bpm: 120.0, beats: Some(4) },
            GridPoint { seconds: 3.2, bpm: 60.0, beats: None },
        ] };
        let beats: Vec<_> = tags.beats().iter().map(|b| (b.ms, b.number, b.bpm_x100)).collect();
        assert_eq!(beats, [
            (200, 3, 12_000), (700, 4, 12_000), (1200, 1, 12_000), (1700, 2, 12_000), (2200, 3, 12_000), (2700, 4, 12_000),
            (3200, 1, 6_000), (4200, 2, 6_000), (5200, 3, 6_000),
        ]);
        assert_eq!(Tags::default().beats(), []);
        let before = Tags { locked: false, duration_ms: 1_000, grid: vec![GridPoint { seconds: -0.25, bpm: 120.0, beats: None }], cues: vec![] };
        assert_eq!(before.beats().iter().map(|b| (b.ms, b.number)).collect::<Vec<_>>(), [(250, 2), (750, 3)]);
    }

    #[test]
    fn unwraps_the_content_in_a_flac_comment() {
        let inner = [&b"application/octet-stream\0\0Serato BeatGrid\0"[..], &[1, 0, 0, 0]].concat();
        let text = base64::engine::general_purpose::STANDARD_NO_PAD.encode(inner);
        assert_eq!(unwrap(text.as_bytes()).unwrap(), [1, 0, 0, 0]);
    }
}
