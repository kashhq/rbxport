//! Writing `database V2` and `.crate` files for a drive. Both start from what
//! is there: records this app did not write are kept byte for byte.
//!
//! The crate layout is Serato's own: [`new_crate`] gives the exact file DJ Pro
//! 4.0.7 wrote for the same tracks and columns [OBS, by the MD5 it records].

use std::collections::HashSet;

use crate::library::{clean_path, Track};
use crate::record::records;
use crate::Result;

/// The columns of a crate Serato 4.0.7 made, comment included.
const COLUMNS: [&str; 8] = ["song", "artist", "album", "genre", "length", "bpm", "key", "comment"];
/// A file name may be 255 UTF-16 units; this leaves room for a few levels.
const LONGEST_NAME: usize = 60;

fn record(tag: &str, data: &[u8]) -> Vec<u8> {
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    [tag.as_bytes(), &length.to_be_bytes(), data].concat()
}

fn text(tag: &str, value: &str) -> Vec<u8> {
    record(tag, &value.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>())
}

/// What a listing already there takes from a new one. The rest of it keeps what
/// Serato or its user changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh { Nothing, Grid, All }

/// A track to list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub track: Track,
    pub refresh: Refresh,
    /// Its file's grid is locked. Serato keeps that here too.
    pub locked: bool,
}

/// What Serato calls the file's type. A WAV is `wave` [DOC, rb2serato].
fn kind(path: &str) -> String {
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "wav" => "wave".into(),
        "aiff" => "aif".into(),
        _ => extension,
    }
}

fn fields(Listing { track, locked, .. }: &Listing) -> Vec<Vec<u8>> {
    let mut fields = vec![text("ttyp", &kind(&track.path)), text("pfil", &track.path)];
    for (tag, value) in [
        ("tsng", &track.title), ("tart", &track.artist), ("talb", &track.album), ("tgen", &track.genre),
        ("tcom", &track.comment), ("tlbl", &track.label), ("tkey", &track.key),
    ] {
        if !value.is_empty() { fields.push(text(tag, value)); }
    }
    if track.bpm_x100 > 0 { fields.push(text("tbpm", &format!("{}.{:02}", track.bpm_x100 / 100, track.bpm_x100 % 100))); }
    if track.duration_sec > 0 { fields.push(text("tlen", &format!("{:02}:{:02}.00", track.duration_sec / 60, track.duration_sec % 60))); }
    if track.added > 0 { fields.push(record("uadd", &track.added.to_be_bytes())); }
    if *locked { fields.push(record("bbgl", &[1])); }
    fields
}

/// `database V2` with `listings` in it, from the one already there.
pub fn database(existing: Option<&[u8]>, listings: &[Listing]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut known = HashSet::new();
    match existing {
        None => out.extend(text("vrsn", "2.0/Serato Scratch LIVE Database")),
        Some(bytes) => for entry in records(bytes)? {
            let ours = if entry.tag == b"otrk" {
                let inside = records(entry.data)?;
                let path = inside.iter().find(|f| f.tag == b"pfil").map(|f| clean_path(f.data)).unwrap_or_default();
                let found = listings.iter().find(|l| l.track.path == path);
                known.insert(path);
                found.filter(|l| l.refresh != Refresh::Nothing).map(|l| {
                    let mut new = fields(l);
                    if l.refresh == Refresh::Grid { new.retain(|field| field.starts_with(b"tbpm") || field.starts_with(b"bbgl")); }
                    // Its other fields, such as the play count, stay. When it
                    // was added stays too.
                    let kept = inside.iter().filter(|f| f.tag == b"uadd" || !new.iter().any(|n| n.starts_with(f.tag)));
                    let has_date = inside.iter().any(|f| f.tag == b"uadd");
                    let mut merged: Vec<u8> = new.iter().filter(|n| !(has_date && n.starts_with(b"uadd"))).flatten().copied().collect();
                    merged.extend(kept.flat_map(crate::record::Record::to_bytes));
                    record("otrk", &merged)
                })
            } else { None };
            out.extend(ours.unwrap_or_else(|| entry.to_bytes()));
        },
    }
    for listing in listings {
        if known.insert(listing.track.path.clone()) { out.extend(record("otrk", &fields(listing).concat())); }
    }
    Ok(out)
}

/// A new crate file listing `paths`.
pub fn new_crate(paths: &[String]) -> Vec<u8> {
    let mut out = text("vrsn", "1.0/Serato ScratchLive Crate");
    out.extend(record("osrt", &[text("tvcn", "#"), record("brev", &[0])].concat()));
    for column in COLUMNS { out.extend(record("ovct", &[text("tvcn", column), text("tvcw", "0")].concat())); }
    for path in paths { out.extend(entry(path)); }
    out
}

fn entry(path: &str) -> Vec<u8> {
    record("otrk", &text("ptrk", path))
}

/// `existing` brought up to date with `paths`. `before` is the list this app
/// last gave it; a crate that no longer matches it was changed in Serato. Then
/// its order, additions and removals stay: tracks gone from the playlist leave
/// it, and tracks new to the playlist go at the end.
pub fn update_crate(existing: &[u8], before: &[String], paths: &[String]) -> Result<Vec<u8>> {
    let (mut head, mut listed) = (Vec::new(), Vec::new());
    for found in records(existing)? {
        if found.tag == b"otrk" {
            let path = records(found.data)?.iter().find(|f| f.tag == b"ptrk").map(|f| clean_path(f.data)).unwrap_or_default();
            listed.push((path, found.to_bytes()));
        } else {
            head.extend(found.to_bytes());
        }
    }
    let same = |list: &[String]| listed.iter().map(|(path, _)| path).eq(list);
    if before == paths || same(paths) { return Ok(existing.to_vec()); }
    if same(before) {
        for path in paths { head.extend(entry(path)); }
        return Ok(head);
    }
    let (was, wanted): (HashSet<&String>, HashSet<&String>) = (before.iter().collect(), paths.iter().collect());
    let present: HashSet<&String> = listed.iter().map(|(path, _)| path).collect();
    for (path, bytes) in &listed {
        if wanted.contains(path) || !was.contains(path) { head.extend(bytes); }
    }
    for path in paths.iter().filter(|path| !was.contains(path) && !present.contains(path)) { head.extend(entry(path)); }
    Ok(head)
}

/// A crate's file name for its place in the tree: each level's name made safe
/// for a FAT drive, joined as Serato joins them.
pub fn crate_file_name(levels: &[&str]) -> String {
    let safe = |name: &&str| {
        let mut name: String = name.chars()
            .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
            .take(LONGEST_NAME).collect();
        // Between levels, so it cannot be in a name.
        while name.contains("%%") { name = name.replace("%%", "%"); }
        let name = name.trim_matches([' ', '%']).trim_end_matches(['.', ' ']).to_owned();
        if name.is_empty() { "Untitled".to_owned() } else { name }
    };
    format!("{}.crate", levels.iter().map(safe).collect::<Vec<_>>().join("%%"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn drive(database: &[u8], crates: &[(&str, &[u8])]) -> crate::library::Library {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_Serato_/Subcrates")).unwrap();
        std::fs::write(dir.path().join("_Serato_/database V2"), database).unwrap();
        for (name, bytes) in crates { std::fs::write(dir.path().join("_Serato_/Subcrates").join(name), bytes).unwrap(); }
        crate::library::read(dir.path()).unwrap().unwrap()
    }

    fn listing(path: &str, title: &str, refresh: bool) -> Listing {
        Listing { refresh: if refresh { Refresh::All } else { Refresh::Nothing }, locked: false, track: Track { path: path.into(), title: title.into(), artist: "Å".into(), key: "8A".into(), bpm_x100: 12_805, duration_sec: 185, added: 9, ..Track::default() } }
    }

    fn paths(of: &[&str]) -> Vec<String> { of.iter().map(|p| (*p).to_owned()).collect() }

    #[test]
    fn a_new_library_reads_back_as_written() {
        let tracks = [listing("Serato Music/Größe.mp3", "Größe", false), listing("Serato Music/b.wav", "B", false)];
        let name = crate_file_name(&["Sets", "Fri: 100%%"]);
        let library = drive(&database(None, &tracks).unwrap(), &[(name.as_str(), &new_crate(&paths(&["Serato Music/b.wav", "Serato Music/Größe.mp3"])))]);
        assert_eq!(library.tracks, tracks.map(|l| l.track));
        assert_eq!(library.crates.iter().map(|c| (c.name.as_str(), c.tracks.len())).collect::<Vec<_>>(), [("Sets", 0), ("Fri_ 100", 2)]);
        assert_eq!(library.crates[1].tracks, ["Serato Music/b.wav", "Serato Music/Größe.mp3"]);
    }

    #[test]
    fn a_crate_starts_with_the_377_bytes_serato_writes() {
        // The header of a 4.0.7 crate with these columns; the whole file was
        // compared by MD5 (`docs/perform/serato-format.md`).
        assert_eq!(new_crate(&[]).len(), 377);
    }

    #[test]
    fn serato_s_own_records_stay_as_they_are() {
        let theirs = [text("vrsn", "2.0/Serato Scratch LIVE Database"), record("otrk", &[text("pfil", "a.mp3"), text("tsng", "Mine"), record("utpc", &[0, 0, 0, 7])].concat()), record("ozzz", b"?")].concat();
        assert_eq!(database(Some(&theirs), &[]).unwrap(), theirs);
        assert_eq!(database(Some(&theirs), &[listing("a.mp3", "New", false)]).unwrap(), theirs);
        let refreshed = database(Some(&theirs), &[listing("a.mp3", "New", true), listing("b.mp3", "B", true)]).unwrap();
        assert!(refreshed.windows(12).any(|w| w == record("utpc", &[0, 0, 0, 7])), "the play count is kept");
        assert_eq!(drive(&refreshed, &[]).tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["New", "B"]);

        let mut grid = Listing { refresh: Refresh::Grid, locked: true, ..listing("a.mp3", "Newer", true) };
        grid.track.bpm_x100 = 9_000;
        let locked = database(Some(&refreshed), &[grid]).unwrap();
        assert!(locked.windows(9).any(|w| w == record("bbgl", &[1])));
        let first = &drive(&locked, &[]).tracks[0];
        assert_eq!((first.title.as_str(), first.bpm_x100), ("New", 9_000), "only its grid");
        assert!(database(Some(&theirs[..theirs.len() - 1]), &[]).is_err(), "a damaged database is never rewritten");
    }

    #[test]
    fn an_updated_crate_keeps_what_was_changed_in_serato() {
        let update = |now: &[&str], before: &[&str], to: &[&str]| {
            let crate_of = |list: &[&str]| new_crate(&paths(list));
            let updated = update_crate(&crate_of(now), &paths(before), &paths(to)).unwrap();
            crate::library::read_crate(&updated).unwrap().join(" ")
        };
        assert_eq!(update(&["a", "b"], &["a", "b"], &["c", "a"]), "c a", "untouched in Serato: the playlist's order");
        assert_eq!(update(&["c", "x", "a", "b"], &["a", "b", "c"], &["a", "b", "c"]), "c x a b", "nothing new: left as it is");
        assert_eq!(update(&["c", "x", "a"], &["a", "b", "c"], &["n", "a", "b"]), "x a n", "b was taken out in Serato, c off the playlist");
        assert_eq!(update(&["b", "a"], &["a"], &["b", "a"]), "b a", "written, but not yet recorded");
    }

    #[test]
    fn crate_names_fit_any_drive_and_keep_their_levels() {
        assert_eq!(crate_file_name(&["A/B", "C%%D", "..."]), "A_B%%C%D%%Untitled.crate");
        assert_eq!(crate_file_name(&["é".repeat(300).as_str()]).chars().count(), LONGEST_NAME + 6);
    }
}
