//! Publishes a cue edit to one track on the stick: its analysis files and,
//! where `exportLibrary.db` has rows for the track's cues, those rows.
//!
//! The same publication as [`super::write_grid`], with its checks: one
//! journal for every file, the original bytes compared under the exclusive
//! lease, and no write when the row, the files or the databases are not the
//! ones the edit was planned on. `export.pdb` holds no cues, so it is read
//! and never written.

use std::path::Path;

use rbl_anlz::cue_edit::RowChange;
use rbl_onelibrary::cues::Mirrored;

use super::{
    check_grid_lock, check_grid_snapshot, db_dir, device_file_is_plain, file_stamp, formats, missing, one_write_error,
    path_key, read_one, read_unlocked, refused, unique_grid_track, Format, GridFile, StickFiles, Track, PUBLICATION,
};
use crate::Result;

/// A cue edit, planned by `rbl_anlz::cue_edit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueWrite {
    /// The audio path of the loaded row; a replaced row must be reloaded.
    pub audio: String,
    /// The track's id in the library it was browsed from.
    pub track: u32,
    /// The analysis files rewritten, volume-relative.
    pub files: Vec<GridFile>,
    pub rows: Vec<RowChange>,
}

pub fn write_cues(root: &Path, format: Format, write: &CueWrite) -> Result<()> {
    check_grid_lock(root)?;
    crate::recover(root)?;
    let dir = db_dir(root)?;
    if !dir.join(format.file_name()).is_file() { return Err(missing(format)); }
    check_grid_lock(root)?;
    let publication = rbl_core::durable::Publication::new(root, PUBLICATION)?;
    let present = formats(root);
    let relative_dir = dir.strip_prefix(root).map_err(std::io::Error::other)?.to_path_buf();
    if present.iter().any(|f| !device_file_is_plain(root, &relative_dir.join(f.file_name()))) {
        return Err(refused("The device database is not a plain file on this device. Nothing was changed."));
    }
    let stamps = || -> Result<Vec<_>> {
        present.iter().map(|f| Ok((file_stamp(&dir.join(f.file_name()))?, file_stamp(&dir.join(format!("{}-wal", f.file_name())))?))).collect()
    };
    let stamp = stamps()?;

    let browsed = read_unlocked(root, format)?;
    let track = unique_grid_track(&browsed, write.track)?;
    if path_key(&track.path) != path_key(&write.audio) {
        return Err(refused("That device row no longer names the loaded audio. Nothing was changed; reload the track."));
    }
    let dat = StickFiles::new(root).locate(&track.analysis_path);
    let ext = rbl_anlz::sibling(&dat, "EXT");
    if write.files.is_empty() || write.files.iter().any(|file| ![&dat, &ext].contains(&&root.join(&file.path))) {
        return Err(refused("Those analysis files no longer belong to this device track. Nothing was changed; reload the track."));
    }
    check_grid_snapshot(root, &write.files)?;

    let mut files = Vec::with_capacity(write.files.len() + 3);
    for file in &write.files {
        rbl_anlz::parse(&file.replacement).map_err(|_| refused("The edited analysis file did not read back. Nothing was changed."))?;
        let staged = publication.stage().join(&file.path);
        if let Some(parent) = staged.parent() { rbl_core::durable::create_dir_all(parent)?; }
        rbl_core::durable::write(&staged, &file.replacement)?;
        files.push(file.path.clone());
    }

    if let Some(row) = one_library_row(root, format, track, &present)? {
        let name = Format::OneLibrary.file_name();
        let staged_dir = publication.stage().join(&relative_dir);
        rbl_core::durable::create_dir_all(&staged_dir)?;
        let staged = staged_dir.join(name);
        let (wal, shm) = (format!("{name}-wal"), format!("{name}-shm"));
        std::fs::copy(dir.join(name), &staged)?;
        if dir.join(&wal).is_file() { std::fs::copy(dir.join(&wal), staged_dir.join(&wal))?; }
        let mirrored = rbl_onelibrary::cues::mirror(&staged, row, &write.rows).map_err(one_write_error)?;
        // The rollback journal leaves nothing beside the file; a stale
        // `-wal` or `-shm` on the stick goes with the publication.
        for sidecar in [&wal, &shm] { let _ = std::fs::remove_file(staged_dir.join(sidecar)); }
        match mirrored {
            Mirrored::BankHeld => return Err(refused("A Hot Cue Bank on this USB uses that cue. Nothing was changed; remove it from the bank in rekordbox first.")),
            Mirrored::Untouched => std::fs::remove_file(&staged)?,
            Mirrored::Changed => {
                if !read_one(&staged)?.1.iter().any(|t| t.id == row) {
                    return Err(refused("The edited device library did not read back as planned. Nothing was changed."));
                }
                files.extend([relative_dir.join(&wal), relative_dir.join(&shm), relative_dir.join(name)]);
            }
        }
    }

    crate::catalogs::commit_player_catalogs_checked(&publication, files, || -> Result<()> {
        if db_dir(root)? != dir || formats(root) != present || stamps()? != stamp {
            return Err(refused("The device library changed while it was being edited. Nothing was changed; try again."));
        }
        check_grid_snapshot(root, &write.files)
    })
}

/// The track's row in `exportLibrary.db`, when the stick has that library
/// and the track is in it. The rows go with the analysis files, so a row for
/// the same audio that names other files is refused rather than guessed at.
fn one_library_row(root: &Path, format: Format, track: &Track, present: &[Format]) -> Result<Option<u32>> {
    if format == Format::OneLibrary { return Ok(Some(track.id)); }
    if !present.contains(&Format::OneLibrary) { return Ok(None); }
    let library = read_unlocked(root, Format::OneLibrary)?;
    let audio = path_key(&track.path);
    let mut same_audio = library.tracks.iter().filter(|t| path_key(&t.path) == audio);
    let Some(row) = same_audio.next() else { return Ok(None) };
    if same_audio.next().is_some() || path_key(&row.analysis_path) != path_key(&track.analysis_path) {
        return Err(refused("The paired device rows do not uniquely identify the same audio. Nothing was changed; reload or repair this device library."));
    }
    Ok(Some(unique_grid_track(&library, row.id)?.id))
}
