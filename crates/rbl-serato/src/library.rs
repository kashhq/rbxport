//! `_Serato_/database V2` and `Subcrates/*.crate`.
//!
//! Paths in both are relative to the drive, with `/` between parts and no
//! leading slash [OBS, Serato DJ Pro 4.0.7: `Users/...` for the main drive].
//! A crate's name is its file's; `%%` separates a crate from the one it is in
//! [OBS, 4.0.7: `DJ Sets%%Crate 1.crate`].

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use crate::record::{records, text};
use crate::{Error, Result};

const FOLDER: &str = "_Serato_";
/// Between a crate's name and its parent's, in the file name.
const NESTED: &str = "%%";
/// Larger than any real library; stops a damaged drive from filling memory.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// A track as Serato lists it. Text it does not have is empty, numbers 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Track {
    /// Relative to the drive's root, `/` between parts.
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub comment: String,
    pub label: String,
    pub key: String,
    pub bpm_x100: u32,
    pub duration_sec: u32,
    /// Seconds since 1970.
    pub added: u32,
}

/// A crate. One that only holds others may have no file, and no tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crate {
    /// 1 upward, in tree order: a crate comes after the one it is in.
    pub id: u32,
    /// 0 at the top level.
    pub parent: u32,
    pub name: String,
    /// Track paths in the crate's own order, as [`Track::path`] spells them.
    pub tracks: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub crates: Vec<Crate>,
    /// Crate files that could not be read. The rest are still shown.
    pub damaged: usize,
}

/// Whether the drive at `root` has a library this can read.
pub fn is_present(root: &Path) -> bool {
    root.join(FOLDER).join("database V2").is_file() || root.join(FOLDER).join("Subcrates").is_dir()
}

/// Reads the library on the drive at `root`, or `None` when it has none.
pub fn read(root: &Path) -> Result<Option<Library>> {
    if !is_present(root) { return Ok(None); }
    let folder = root.join(FOLDER);
    let mut library = Library::default();
    let database = folder.join("database V2");
    if database.is_file() { library.tracks = parse_database(&read_file(&database)?)?; }

    let mut files = BTreeMap::new();
    if folder.join("Subcrates").is_dir() {
        for entry in std::fs::read_dir(folder.join("Subcrates"))? {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            // `._` files are what macOS leaves beside a file on a FAT drive.
            let Some(stem) = name.strip_suffix(".crate").filter(|stem| !stem.is_empty() && !name.starts_with("._")) else { continue };
            match read_file(&path).and_then(|bytes| read_crate(&bytes)) {
                Ok(tracks) => { files.insert(stem.split(NESTED).map(str::to_owned).collect::<Vec<_>>(), tracks); }
                Err(error) => {
                    tracing::warn!(%error, "a Serato crate cannot be read");
                    library.damaged += 1;
                }
            }
        }
    }
    library.crates = tree(files);

    // A crate can list a track the database does not: show it by its file
    // name rather than leaving a gap in the crate.
    let mut known: HashSet<String> = library.tracks.iter().map(|t| t.path.clone()).collect();
    for path in library.crates.iter().flat_map(|c| &c.tracks) {
        if known.insert(path.clone()) { library.tracks.push(Track { title: file_stem(path), path: path.clone(), ..Track::default() }); }
    }
    Ok(Some(library))
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > MAX_FILE_BYTES { return Err(Error::Damaged("a file is too large")); }
    Ok(std::fs::read(path)?)
}

fn file_stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_owned()
}

/// Crates in tree order, by name. A parent with no file of its own is added.
/// [UNKNOWN] Serato's own order is in `neworder.pref`, not read yet.
fn tree(files: BTreeMap<Vec<String>, Vec<String>>) -> Vec<Crate> {
    let mut all = files.clone();
    for path in files.into_keys() {
        for depth in 1..path.len() { all.entry(path[..depth].to_vec()).or_default(); }
    }
    let mut ids: BTreeMap<Vec<String>, u32> = BTreeMap::new();
    // A `BTreeMap` of name lists sorts a parent before what is in it.
    (1_u32..).zip(all).map(|(id, (path, tracks))| {
        let parent = path.split_last().and_then(|(_, above)| ids.get(above)).copied().unwrap_or(0);
        let name = path.last().cloned().unwrap_or_default();
        ids.insert(path, id);
        Crate { id, parent, name, tracks }
    }).collect()
}

pub(crate) fn clean_path(data: &[u8]) -> String {
    text(data).replace('\\', "/").trim_start_matches('/').to_owned()
}

/// The paths a crate file lists, in its order.
pub fn read_crate(bytes: &[u8]) -> Result<Vec<String>> {
    let mut tracks = Vec::new();
    for track in records(bytes)?.iter().filter(|r| r.tag == b"otrk") {
        let fields = records(track.data)?;
        if let Some(path) = fields.iter().find(|r| r.tag == b"ptrk").map(|r| clean_path(r.data)).filter(|p| !p.is_empty()) {
            tracks.push(path);
        }
    }
    Ok(tracks)
}

fn parse_database(bytes: &[u8]) -> Result<Vec<Track>> {
    let mut tracks = Vec::new();
    for record in records(bytes)?.iter().filter(|r| r.tag == b"otrk") {
        let mut track = Track::default();
        for field in records(record.data)? {
            match field.tag {
                b"pfil" => track.path = clean_path(field.data),
                b"tsng" => track.title = text(field.data),
                b"tart" => track.artist = text(field.data),
                b"talb" => track.album = text(field.data),
                b"tgen" => track.genre = text(field.data),
                b"tcom" => track.comment = text(field.data),
                b"tlbl" => track.label = text(field.data),
                b"tkey" => track.key = text(field.data),
                b"tbpm" => track.bpm_x100 = bpm_x100(&text(field.data)),
                b"tlen" => track.duration_sec = seconds(&text(field.data)),
                b"uadd" => track.added = <[u8; 4]>::try_from(field.data).map_or(0, u32::from_be_bytes),
                _ => {}
            }
        }
        if track.path.is_empty() { continue; }
        if track.title.is_empty() { track.title = file_stem(&track.path); }
        tracks.push(track);
    }
    Ok(tracks)
}

/// `115.00` as 11500; 0 for anything that is not a tempo.
fn bpm_x100(text: &str) -> u32 {
    let bpm = text.trim().parse::<f64>().unwrap_or(0.0);
    if !(1.0..=999.0).contains(&bpm) { return 0; }
    // In range just above, so the cast is exact to the rounding.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    { (bpm * 100.0).round() as u32 }
}

/// `03:38.45`, `1:02:03`, `03m38s` or plain seconds; the formats differ by
/// version and none is documented, so what does not parse is 0, not an error.
fn seconds(text: &str) -> u32 {
    let mut total = 0_u32;
    for part in text.trim().split(|c: char| c == ':' || c.is_ascii_alphabetic()).filter(|p| !p.trim().is_empty()) {
        let whole = part.trim().split('.').next().unwrap_or_default();
        let Ok(value) = whole.parse::<u32>() else { return 0 };
        total = total.saturating_mul(60).saturating_add(value);
    }
    total
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn record(tag: &str, data: &[u8]) -> Vec<u8> {
        [tag.as_bytes(), &u32::try_from(data.len()).unwrap().to_be_bytes(), data].concat()
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    fn crate_of(paths: &[&str]) -> Vec<u8> {
        let mut file = record("vrsn", &utf16("1.0/Serato ScratchLive Crate"));
        file.extend(record("osrt", &record("brev", &[0])));
        for path in paths { file.extend(record("otrk", &record("ptrk", &utf16(path)))); }
        file
    }

    fn drive(database: &[u8], crates: &[(&str, Vec<u8>)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_Serato_/Subcrates")).unwrap();
        std::fs::write(dir.path().join("_Serato_/database V2"), database).unwrap();
        for (name, bytes) in crates { std::fs::write(dir.path().join("_Serato_/Subcrates").join(name), bytes).unwrap(); }
        dir
    }

    #[test]
    fn reads_tracks_and_nested_crates_in_their_order() {
        let fields = [
            record("ttyp", &utf16("mp3")), record("pfil", &utf16("Music/Größe.mp3")), record("tsng", &utf16("Größe")),
            record("tbpm", &utf16("127.98")), record("tlen", &utf16("03:38.45")), record("uadd", &7_u32.to_be_bytes()), record("bmis", &[0]),
        ].concat();
        let database = [record("vrsn", &utf16("2.0/Serato Scratch LIVE Database")), record("otrk", &fields)].concat();
        let dir = drive(&database, &[
            ("Sets%%Friday.crate", crate_of(&["Music/b.mp3", "Music/Größe.mp3", "Music/b.mp3"])),
            ("Alone.crate", crate_of(&[])),
            ("._Alone.crate", b"junk".to_vec()),
            ("Broken.crate", b"otrk\0\0\0\x09x".to_vec()),
        ]);
        let library = read(dir.path()).unwrap().unwrap();
        assert_eq!(library.tracks[0], Track {
            path: "Music/Größe.mp3".into(), title: "Größe".into(), bpm_x100: 12_798, duration_sec: 218, added: 7, ..Track::default()
        });
        assert_eq!((library.tracks.len(), library.tracks[1].title.as_str()), (2, "b"), "a crate's unknown track is listed once, by file name");
        let crates: Vec<_> = library.crates.iter().map(|c| (c.id, c.parent, c.name.as_str(), c.tracks.len())).collect();
        assert_eq!(crates, [(1, 0, "Alone", 0), (2, 0, "Sets", 0), (3, 2, "Friday", 3)]);
        assert_eq!(library.crates[2].tracks, ["Music/b.mp3", "Music/Größe.mp3", "Music/b.mp3"]);
        assert_eq!(library.damaged, 1);
    }

    #[test]
    fn a_drive_without_serato_has_no_library_and_a_cut_database_is_refused() {
        assert_eq!(read(tempfile::tempdir().unwrap().path()).unwrap(), None);
        let whole = record("otrk", &record("pfil", &utf16("a.mp3")));
        let dir = drive(&whole[..whole.len() - 1], &[]);
        assert!(matches!(read(dir.path()), Err(Error::Damaged(_))));
    }

    #[test]
    fn lengths_and_tempos_nobody_can_read_are_zero() {
        assert_eq!(["3:05", "1:00:01", "03m38s4", "61.9", "", "n/a"].map(seconds), [185, 3601, 13_084, 61, 0, 0]);
        assert_eq!(["120", "0", "", "abc", "-4"].map(bpm_x100), [12_000, 0, 0, 0, 0]);
    }
}
