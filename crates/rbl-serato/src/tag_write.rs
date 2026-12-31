//! Writing Serato's cues and grid into an audio file. The file must be a copy:
//! nothing in this app writes tags to a file of the user's collection.

use std::path::Path;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine;
use lofty::config::{ParseOptions, ParsingMode, WriteOptions};
use lofty::file::AudioFile;
use lofty::id3::v2::{BinaryFrame, Frame, FrameFlags, FrameId, GeneralEncapsulatedObject, Id3v2Tag, Id3v2Version};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Atom, AtomData, AtomIdent, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::tag::TagExt;
use lofty::TextEncoding;

use crate::tags::{self, Beat, Cue, GridPoint, BPM_LOCK, GRID, MARKERS};
use crate::{Error, Result};

/// The older cue tag. Serato prefers it where both exist [DOC], so one left
/// from an earlier Serato would hide the cues written here.
const OLD_MARKERS: &str = "Serato Markers_";
const MIME: &str = "application/octet-stream";
/// Serato pads its cue tag to at least this [DOC].
const MARKERS_LENGTH: usize = 470;
/// How far a beat may sit from where the grid's points put it.
const BEAT_TOLERANCE_MS: f64 = 4.0;

/// The colours Serato's cue colour picker stores [DOC, serato-tags].
const COLOURS: [[u8; 3]; 18] = [
    [0xCC, 0x00, 0x00], [0xCC, 0x44, 0x00], [0xCC, 0x88, 0x00], [0xCC, 0xCC, 0x00], [0x88, 0xCC, 0x00], [0x44, 0xCC, 0x00],
    [0x00, 0xCC, 0x00], [0x00, 0xCC, 0x44], [0x00, 0xCC, 0x88], [0x00, 0xCC, 0xCC], [0x00, 0x88, 0xCC], [0x00, 0x44, 0xCC],
    [0x00, 0x00, 0xCC], [0x44, 0x00, 0xCC], [0x88, 0x00, 0xCC], [0xCC, 0x00, 0xCC], [0xCC, 0x00, 0x88], [0xCC, 0x00, 0x44],
];

/// The Serato cue colour nearest `rgb`.
pub fn nearest_colour(rgb: [u8; 3]) -> [u8; 3] {
    let distance = |other: &[u8; 3]| rgb.iter().zip(other).map(|(a, b)| u32::from(a.abs_diff(*b)).pow(2)).sum::<u32>();
    COLOURS.iter().min_by_key(|colour| distance(colour)).copied().unwrap_or_default()
}

/// Whether Serato keeps cues in this kind of file.
pub fn is_taggable(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["mp3", "wav", "aif", "aiff", "flac", "m4a", "mp4"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// Puts `cues` and `grid` in the file at `copy`, the grid locked, or Serato's
/// analysis would replace it [OBS, 4.0.7]. `None` or an empty grid leaves what
/// the file has, as does everything else Serato keeps beside them. Reads them
/// back before it answers.
pub fn write(copy: &Path, cues: Option<&[Cue]>, grid: &[GridPoint]) -> Result<()> {
    write_with(copy, cues, grid, true)
}

/// As Serato's analysis leaves a file, for tests.
#[doc(hidden)]
pub fn write_unlocked(copy: &Path, cues: &[Cue], grid: &[GridPoint]) -> Result<()> {
    write_with(copy, Some(cues), grid, false)
}

/// `lock` is what the lock becomes along with a grid.
fn write_with(copy: &Path, cues: Option<&[Cue]>, grid: &[GridPoint], lock: bool) -> Result<()> {
    let lock = (!grid.is_empty()).then_some(lock);
    if !is_taggable(copy) || (cues.is_none() && grid.is_empty()) { return Ok(()); }
    // Cues first, then loops, as Serato lists them.
    let listed = cues.map(|cues| {
        let (mut listed, held): (Vec<Cue>, Vec<Cue>) = cues.iter().cloned().partition(|cue| cue.end_ms.is_none());
        listed.extend(held);
        listed
    });
    let ((existing, _), _) = tags::raw(copy)?;
    let entries = existing.as_deref().map(tags::entries).unwrap_or_default();
    // One that cannot be read is not rewritten just to lock the grid.
    let unreadable = existing.is_some() && entries.is_empty();
    let markers = (cues.is_some() || !unreadable).then(|| markers(entries, listed.as_deref(), lock));
    let beatgrid = (!grid.is_empty()).then(|| beatgrid(grid));
    let (markers, beatgrid) = (markers.as_deref(), beatgrid.as_deref());
    let mut file = std::io::BufReader::new(std::fs::File::open(copy)?);
    // Cover art is read, since whatever is not read is not written back.
    let options = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    match copy.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "mp3" => id3(MpegFile::read_from(&mut file, options)?.remove_id3v2(), copy, cues.is_some(), markers, beatgrid)?,
        "wav" => id3(WavFile::read_from(&mut file, options)?.remove_id3v2(), copy, cues.is_some(), markers, beatgrid)?,
        "aif" | "aiff" => id3(AiffFile::read_from(&mut file, options)?.remove_id3v2(), copy, cues.is_some(), markers, beatgrid)?,
        "flac" => {
            let comments: Vec<_> = [("SERATO_MARKERS_V2", MARKERS, markers), ("SERATO_BEATGRID", GRID, beatgrid)].into_iter()
                .filter_map(|(key, name, content)| Some((key, wrap(name, content?)))).collect();
            let changed = flac_with(&std::fs::read(copy)?, &comments).ok_or(Error::Damaged("the FLAC header could not be read"))?;
            std::fs::write(copy, changed)?;
        }
        _ => {
            let mut tag = Mp4File::read_from(&mut file, options)?.remove_ilst().unwrap_or_default();
            for (key, name, content) in [("markersv2", MARKERS, markers), ("beatgrid", GRID, beatgrid)] {
                let Some(content) = content else { continue };
                let ident = AtomIdent::Freeform { mean: "com.serato.dj".into(), name: key.into() };
                tag.replace_atom(Atom::new(ident, AtomData::UTF8(wrap(name, content))));
            }
            tag.save_to_path(copy, WriteOptions::default())?;
        }
    }
    let found = tags::read(copy)?;
    let near = |a: &GridPoint, b: &GridPoint| (a.seconds - b.seconds).abs() < 0.001 && (a.bpm - b.bpm).abs() < 0.01 && a.beats == b.beats;
    let same_grid = found.grid.len() == grid.len() && found.grid.iter().zip(grid).all(|(a, b)| near(a, b));
    if listed.is_some_and(|listed| found.cues != listed) || (!grid.is_empty() && (!same_grid || markers.is_some() && Some(found.locked) != lock)) {
        return Err(Error::Damaged("the tags did not read back as written"));
    }
    Ok(())
}

/// `file` with these comments in place of any of the same name. Written here
/// because lofty 0.22.4 overwrites a byte of the audio when the header does
/// not end in padding [OBS]. Every other block and the audio stay as they are.
fn flac_with(file: &[u8], comments: &[(&str, String)]) -> Option<Vec<u8>> {
    const COMMENTS: u8 = 4;
    const PADDING: u8 = 1;
    // Some files have an ID3 tag in front.
    let start = if file.starts_with(b"ID3") { 10 + file.get(6..10)?.iter().fold(0, |size, &b| size << 7 | usize::from(b)) } else { 0 };
    let mut rest = file.get(start..)?.strip_prefix(b"fLaC")?;
    let le = |bytes: &[u8]| Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize);
    let mut blocks: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut kept = Vec::new();
    let mut vendor: &[u8] = b"";
    loop {
        let (kind, last) = (rest.first()? & 0x7F, rest.first()? & 0x80 != 0);
        let size = u32::from_be_bytes([0, *rest.get(1)?, *rest.get(2)?, *rest.get(3)?]) as usize;
        let mut body = rest.get(4..4 + size)?;
        rest = &rest[4 + size..];
        if kind == COMMENTS {
            let mut next = || -> Option<&[u8]> {
                let size = le(body)?;
                let found = body.get(4..4_usize.checked_add(size)?)?;
                body = &body[4 + size..];
                Some(found)
            };
            vendor = next()?;
            let count = le(body)?;
            body = &body[4..];
            for _ in 0..count {
                let size = le(body)?;
                let comment = body.get(4..4_usize.checked_add(size)?)?;
                body = &body[4 + size..];
                let name = comment.split(|&b| b == b'=').next().unwrap_or_default();
                if !comments.iter().any(|(key, _)| name.eq_ignore_ascii_case(key.as_bytes())) { kept.push(comment.to_vec()); }
            }
        } else if kind != PADDING {
            blocks.push((kind, body.to_vec()));
        }
        if last { break; }
    }
    kept.extend(comments.iter().map(|(key, value)| format!("{key}={value}").into_bytes()));
    let sized = |bytes: &[u8]| -> Option<Vec<u8>> { Some([&u32::try_from(bytes.len()).ok()?.to_le_bytes()[..], bytes].concat()) };
    let mut body = sized(vendor)?;
    body.extend(u32::try_from(kept.len()).ok()?.to_le_bytes());
    for comment in &kept { body.extend(sized(comment)?); }
    // The stream's description comes first; players expect that.
    blocks.insert(1.min(blocks.len()), (COMMENTS, body));
    blocks.push((PADDING, vec![0; 1024]));
    let mut out = [&file[..start], b"fLaC"].concat();
    let end = blocks.len() - 1;
    for (at, (kind, body)) in blocks.iter().enumerate() {
        let size = u32::try_from(body.len()).ok().filter(|size| *size < 1 << 24)?.to_be_bytes();
        out.extend([kind | if at == end { 0x80 } else { 0 }, size[1], size[2], size[3]]);
        out.extend(body);
    }
    out.extend(rest);
    Some(out)
}

fn id3(tag: Option<Id3v2Tag>, copy: &Path, new_cues: bool, markers: Option<&[u8]>, beatgrid: Option<&[u8]>) -> Result<()> {
    let mut tag = tag.unwrap_or_default();
    // Kept at the version it has: players differ in what they make of 2.4.
    let mut options = WriteOptions::default();
    if tag.original_version() == Id3v2Version::V3 { options.use_id3v23(true); }
    let named = |frame: &Frame<'_>, name: &str| match frame {
        Frame::Binary(raw) if frame.id_str() == "GEOB" =>
            GeneralEncapsulatedObject::parse(&raw.data, FrameFlags::default()).is_ok_and(|object| object.descriptor.as_deref() == Some(name)),
        _ => false,
    };
    tag.retain(|frame| !(markers.is_some() && (named(frame, MARKERS) || new_cues && named(frame, OLD_MARKERS)) || beatgrid.is_some() && named(frame, GRID)));
    for (name, content) in [(MARKERS, markers), (GRID, beatgrid)] {
        let Some(content) = content else { continue };
        let object = GeneralEncapsulatedObject::new(TextEncoding::Latin1, Some(MIME.into()), None, Some(name.into()), content.to_vec());
        tag.insert(Frame::Binary(BinaryFrame::new(FrameId::Valid("GEOB".into()), object.as_bytes())));
    }
    tag.save_to_path(copy, options)?;
    Ok(())
}

/// Base64 as Serato writes it: lines of 72, no padding.
fn lines(plain: &[u8]) -> Vec<u8> {
    STANDARD_NO_PAD.encode(plain).as_bytes().chunks(72).collect::<Vec<_>>().join(&b'\n')
}

/// The frame inside a FLAC comment or M4A atom.
fn wrap(name: &str, content: &[u8]) -> String {
    String::from_utf8_lossy(&lines(&[MIME.as_bytes(), &[0, 0], name.as_bytes(), &[0], content].concat())).into_owned()
}

/// The cue tag from its present entries, with `cues` in place of its own when
/// there are any to put, and the grid's lock as it was unless `lock` says.
fn markers(present: Vec<(Vec<u8>, Vec<u8>)>, cues: Option<&[Cue]>, lock: Option<bool>) -> Vec<u8> {
    let entry = |kind: &[u8], data: &[u8]| [kind, &[0], &u32::try_from(data.len()).unwrap_or(0).to_be_bytes(), data].concat();
    let mut plain = vec![1, 1];
    if !present.iter().any(|(kind, _)| kind == b"COLOR") { plain.extend(entry(b"COLOR", &[0, 0xFF, 0xFF, 0xFF])); }
    let (mut color, mut after, mut locked) = (Vec::new(), Vec::new(), vec![0]);
    for (kind, data) in present {
        match kind.as_slice() {
            BPM_LOCK => locked = data,
            b"CUE" | b"LOOP" if cues.is_some() => {}
            b"COLOR" => color.extend(entry(&kind, &data)),
            _ => after.extend(entry(&kind, &data)),
        }
    }
    plain.extend(color);
    for cue in cues.unwrap_or_default() {
        let start = [&[0, cue.index][..], &cue.start_ms.to_be_bytes()].concat();
        let rest = [&[0][..], &cue.rgb, &[0, 0], cue.name.as_bytes(), &[0]].concat();
        plain.extend(match cue.end_ms {
            None => entry(b"CUE", &[start, rest].concat()),
            Some(end) => entry(b"LOOP", &[&start[..], &end.to_be_bytes(), &[0xFF; 4], &rest].concat()),
        });
    }
    plain.extend(after);
    plain.extend(entry(BPM_LOCK, &lock.map_or(locked, |lock| vec![u8::from(lock)])));
    plain.push(0);
    let mut content = [&[1, 1][..], &lines(&plain)].concat();
    content.resize(content.len().max(MARKERS_LENGTH - 1) + 1, 0);
    content
}

fn beatgrid(grid: &[GridPoint]) -> Vec<u8> {
    let mut content = vec![1, 0];
    content.extend(u32::try_from(grid.len()).unwrap_or(0).to_be_bytes());
    for point in grid {
        // Serato stores both as f32.
        #[allow(clippy::cast_possible_truncation)]
        let (at, bpm) = (point.seconds as f32, point.bpm as f32);
        content.extend(at.to_be_bytes());
        content.extend(point.beats.unwrap_or(bpm.to_bits()).to_be_bytes());
    }
    // 4.0.7 ends here; older versions add one byte [OBS, DOC].
    content
}

/// The fewest points that put every one of `beats` where it is. Each point is
/// the first beat of a bar, as Serato takes it.
pub fn grid_of(beats: &[Beat]) -> Vec<GridPoint> {
    let bars: Vec<usize> = (0..beats.len()).filter(|&at| beats[at].number == 1).collect();
    let Some(&first) = bars.first() else { return Vec::new() };
    let ms = |at: usize| f64::from(beats[at].ms);
    #[allow(clippy::cast_precision_loss)]
    let fits = |from: usize, to: usize| {
        let step = (ms(to) - ms(from)) / (to - from) as f64;
        step > 0.0 && (from..=to).all(|at| {
            (ms(from) + step * (at - from) as f64 - ms(at)).abs() <= BEAT_TOLERANCE_MS && (beats[at].number == 1) == ((at - from) % 4 == 0)
        })
    };
    let last = beats.len() - 1;
    let mut points = Vec::new();
    let mut from = first;
    loop {
        // From here to the end of the file on one tempo.
        if last == from || fits(from, last) {
            #[allow(clippy::cast_precision_loss)]
            let bpm = if last == from { f64::from(beats[from].bpm_x100) / 100.0 } else { 60_000.0 * (last - from) as f64 / (ms(last) - ms(from)) };
            points.push(GridPoint { seconds: ms(from) / 1000.0, bpm, beats: None });
            break;
        }
        // Otherwise to the furthest bar one tempo reaches, or just the next.
        let ahead = &bars[bars.partition_point(|&bar| bar <= from)..];
        let reach = ahead.iter().take_while(|&&bar| fits(from, bar)).last().or_else(|| ahead.first()).copied();
        let Some(to) = reach else {
            points.push(GridPoint { seconds: ms(from) / 1000.0, bpm: f64::from(beats[from].bpm_x100) / 100.0, beats: None });
            break;
        };
        #[allow(clippy::cast_precision_loss)]
        let bpm = 60_000.0 * (to - from) as f64 / (ms(to) - ms(from));
        points.push(GridPoint { seconds: ms(from) / 1000.0, bpm, beats: u32::try_from(to - from).ok() });
        from = to;
    }
    // What `tags::read` would refuse is not written.
    if points.iter().any(|p| !(1.0..=999.0).contains(&p.bpm)) { return Vec::new(); }
    points
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::tags::Tags;

    fn steady(bpm: f64, from_ms: f64, first: u8, count: u32) -> Vec<Beat> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        (0..count).map(|n| Beat { ms: (from_ms + 60_000.0 / bpm * f64::from(n)).round() as u32, number: ((u32::from(first) - 1 + n) % 4 + 1) as u8, bpm_x100: (bpm * 100.0) as u16 }).collect()
    }

    fn written_out(beats: &[Beat]) -> Vec<Beat> {
        Tags { grid: grid_of(beats), duration_ms: beats.last().unwrap().ms + 10, cues: vec![], locked: false }.beats()
    }

    fn assert_near(a: &[Beat], b: &[Beat]) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) { assert!(a.ms.abs_diff(b.ms) <= 5 && a.number == b.number, "{a:?} {b:?}"); }
    }

    #[test]
    fn a_steady_grid_is_one_point_and_a_changing_one_follows_every_beat() {
        let even = steady(127.98, 230.0, 3, 700);
        let points = grid_of(&even);
        assert_eq!(points.len(), 1);
        assert!((points[0].bpm - 127.98).abs() < 0.01, "{points:?}");
        assert_near(&written_out(&even), &even);

        let mut mixed = steady(120.0, 400.0, 1, 64);
        mixed.extend(steady(90.0, 32_400.0, 1, 33));
        assert_eq!(grid_of(&mixed).iter().map(|p| p.beats).collect::<Vec<_>>(), [Some(64), None]);
        assert_near(&written_out(&mixed), &mixed);

        // Played live: every bar a little off the last.
        let mut live = Vec::new();
        let mut at = 100.0;
        for bar in 0..60 { let bpm = 118.0 + f64::from(bar % 7); live.extend(steady(bpm, at, 1, 4)); at += 240_000.0 / bpm; }
        assert_near(&written_out(&live), &live);
    }

    #[test]
    fn a_grid_nobody_can_place_is_left_out() {
        assert_eq!(grid_of(&[]), []);
        let nowhere = Beat { ms: 5, number: 2, bpm_x100: 12_000 };
        assert_eq!(grid_of(&[nowhere]), []);
        assert_eq!(grid_of(&[Beat { number: 1, ..nowhere }; 6]), []);
    }

    #[test]
    fn a_flac_keeps_its_audio_and_other_blocks() {
        let block = |kind: u8, body: &[u8]| [&[kind, 0, 0, u8::try_from(body.len()).unwrap()][..], body].concat();
        let old = b"\x01\0\0\0v\x02\0\0\0\x07\0\0\0TITLE=x\x12\0\0\0serato_beatgrid=ab";
        // No padding, and the comments last: what lofty gets wrong.
        let file = [&b"fLaC"[..], &block(0, &[9; 34]), &block(6, b"art"), &block(0x84, old), b"\xFF\xF8audio"].concat();
        let new = flac_with(&file, &[("SERATO_BEATGRID", "new".into())]).unwrap();
        let comments = b"\x01\0\0\0v\x02\0\0\0\x07\0\0\0TITLE=x\x13\0\0\0SERATO_BEATGRID=new";
        let padding = [&[0x81, 0, 4, 0][..], &[0; 1024]].concat();
        assert_eq!(new, [&b"fLaC"[..], &block(0, &[9; 34]), &block(4, comments), &block(6, b"art"), &padding, b"\xFF\xF8audio"].concat());
        // Again, and only what was asked for changes.
        assert_eq!(flac_with(&new, &[("SERATO_BEATGRID", "new".into())]).unwrap(), new);
        for cut in 0..file.len() - 7 { assert_eq!(flac_with(&file[..cut], &[]), None, "{cut}"); }
    }

    #[test]
    fn a_rewritten_cue_tag_keeps_what_is_not_ours() {
        let cue = |index| Cue { index, start_ms: 5, end_ms: None, rgb: [0xCC, 0, 0], name: "x".into() };
        let present = |lock: u8| vec![(b"COLOR".to_vec(), vec![0, 1, 2, 3]), (b"CUE".to_vec(), vec![0; 13]), (b"FLIP".to_vec(), vec![7; 9]), (BPM_LOCK.to_vec(), vec![lock])];
        let kinds = |content: &[u8]| tags::entries(content).into_iter().map(|(kind, data)| (String::from_utf8(kind).unwrap(), data)).collect::<Vec<_>>();
        let new = kinds(&markers(present(0), Some(&[cue(1), cue(2)]), Some(true)));
        assert_eq!(new.iter().map(|(kind, _)| kind.as_str()).collect::<Vec<_>>(), ["COLOR", "CUE", "CUE", "FLIP", "BPMLOCK"]);
        assert_eq!((&new[0].1, &new[3].1, &new[4].1), (&vec![0, 1, 2, 3], &vec![7; 9], &vec![1]));
        // Only locking keeps its cues; only cues keeps its lock.
        assert_eq!(kinds(&markers(present(0), None, Some(true))).iter().filter(|(kind, _)| kind == "CUE").count(), 1);
        assert_eq!(kinds(&markers(present(1), Some(&[]), None)).last().unwrap().1, [1]);
        assert_eq!(kinds(&markers(Vec::new(), None, Some(true))).len(), 2);
    }

    #[test]
    fn colours_are_ones_serato_has() {
        assert_eq!(nearest_colour([0xFF, 0x10, 0]), [0xCC, 0, 0]);
        assert_eq!(nearest_colour([0x30, 0x5A, 0xFF]), [0, 0x44, 0xCC]);
    }
}
