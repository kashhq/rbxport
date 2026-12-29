//! Export Playlist for Serato: copies of a playlist's tracks with their hot
//! cues, loops and grid in Serato's own tags, and a crate that lists them.
//!
//! Everything goes beside what the stick holds. The copies have a folder of
//! their own, so a rekordbox sync of the same stick never touches them, and
//! nothing here deletes a file. The collection's files are only read: tags go
//! into a temporary copy on the computer, which is then copied to the stick.
//!
//! A child of `commands.rs`, for its export reservation and selection.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use rbl_export::{ExportWarning, SourcePlaylist, SourceTrack};
use rbl_serato::library::{self, Track};
use rbl_serato::tag_write;
use rbl_serato::tags::{Beat, Cue, GridPoint};
use rbl_serato::write::{self, Listing};
use serde::{Deserialize, Serialize};
use tauri::State;

use super::{blocking, reserve_export, set_export_failure, set_export_stage, ExportReservation, ExportSelection, EXPORT_PROGRESS, HISTORY_EXPORT_PREFIX};
use crate::dto::ExportReportDto;
use crate::error::{AppError, AppResult, ErrorKind};
use crate::state::AppState;

/// Where the copies go, at the stick's root.
const FOLDER: &str = "Serato Music";
/// What this app wrote, in [`FOLDER`].
const RECEIPT: &str = ".rbxport.json";
/// Raised when the tags written for the same cues and grid change, so the
/// next export writes them again.
const TAGS_VERSION: u32 = 1;
/// How many copies are made between saves of the receipt.
const SAVE_EVERY: usize = 10;

/// A copy as this app left it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Copied {
    /// Relative to the stick's root, as Serato lists it.
    path: String,
    size: u64,
    modified: u64,
    hash: String,
    /// The source, cues and grid it was made from.
    recipe: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CrateWritten {
    file: String,
    tracks: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Receipt {
    tracks: BTreeMap<String, Copied>,
    crates: BTreeMap<String, CrateWritten>,
}

impl Receipt {
    fn load(root: &Path) -> AppResult<Self> {
        match std::fs::read(root.join(FOLDER).join(RECEIPT)) {
            Ok(bytes) => serde_json::from_slice(&bytes).or_else(|error| {
                // Without it every track is copied again beside the old one,
                // which only costs space.
                tracing::warn!(%error, "the Serato export's record on the stick cannot be read");
                Ok(Self::default())
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(stick_error(&error)),
        }
    }

    fn save(&self, root: &Path) -> AppResult<()> {
        let bytes = serde_json::to_vec(self).map_err(|e| AppError::internal(e.to_string()))?;
        rbl_core::durable::create_dir_all(root.join(FOLDER)).map_err(|e| stick_error(&e))?;
        rbl_core::durable::write(&root.join(FOLDER).join(RECEIPT), &bytes).map_err(|e| stick_error(&e))
    }
}

fn stick_error(error: &std::io::Error) -> AppError {
    let said = if error.kind() == std::io::ErrorKind::StorageFull { "There is not enough free space on the USB." } else { "The USB could not be written." };
    AppError::new(ErrorKind::Internal, said).with_detail(error.to_string())
}

fn library_error(error: &rbl_serato::Error) -> AppError {
    AppError::new(ErrorKind::Malformed, "The Serato library on this USB could not be read, so nothing was changed.").with_detail(error.to_string())
}

fn is_serato_running() -> bool {
    rbl_db::process_running(|name| name.starts_with("serato dj"))
}

/// Export Playlist for Serato: `playlist` is what `export_playlist` takes.
#[tauri::command]
pub async fn export_playlist_to_serato<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: State<'_, Arc<AppState>>, playlist: String, destination: String,
) -> AppResult<ExportReportDto> {
    let library = state.library()?;
    let share = state.share_root();
    let state = Arc::clone(&state);
    let done = app.clone();
    let report = blocking("export_playlist_to_serato", move || {
        if is_serato_running() { return Err(AppError::new(ErrorKind::ReadOnly, "Quit Serato before exporting to this USB.")); }
        let root = Path::new(&destination);
        let reservation = reserve_export(&app, root, None)?;
        let history = playlist.strip_prefix(HISTORY_EXPORT_PREFIX).map(str::parse::<u64>).transpose()
            .map_err(|_| AppError::new(ErrorKind::NotFound, "That history is not in the library."))?;
        let playlists = if history.is_some() { Vec::new() } else { vec![playlist] };
        let selection = ExportSelection::from_sources(&state, &library, &share, &playlists, history.as_slice(), &[], false)?;
        let result = export(root, &selection.tracks, &selection.playlists, selection.sync.db_id, &|| reservation.check(root), &mut |at, title| {
            // From here on it is seconds, and stopping would leave it half listed.
            if at == selection.tracks.len() { set_export_stage(&app, root, "writing"); } else { progress(&reservation, "copying", at, selection.tracks.len(), title); }
        });
        match &result {
            Ok(report) => {
                progress(&reservation, "done", selection.tracks.len(), selection.tracks.len(), "");
                tracing::info!(device = %root.display(), tracks = report.tracks, added = report.tracks_added, updated = report.tracks_updated, kept = report.kept_existing, failed = report.failed.len(), "exported a playlist for Serato");
            }
            Err(error) => {
                tracing::warn!(device = %root.display(), %error, detail = error.detail.as_deref().unwrap_or(""), "the Serato export stopped");
                // A cancelled one says so when the reservation ends.
                if error.kind != ErrorKind::Cancelled { set_export_failure(&app, root, error.message.clone()); }
            }
        }
        result
    })
    .await?;
    let _ = tauri::Emitter::emit(&done, "export:done", &report);
    Ok(report)
}

fn progress<R: tauri::Runtime>(job: &ExportReservation<R>, state: &'static str, done: usize, total: usize, title: &str) {
    let Ok(mut jobs) = EXPORT_PROGRESS.lock() else { return };
    let Some(shown) = jobs.get_mut(&job.path) else { return };
    (shown.state, shown.done, shown.total) = (state, count(done), count(total));
    title.clone_into(&mut shown.title);
    shown.can_cancel = state != "done";
    shown.sequence += 1;
    let _ = tauri::Emitter::emit(&job.app, "export:progress", shown.clone());
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Hot cues A to H and their loops. Serato has no memory cues and no more
/// than eight of each, so the rest stay behind.
fn cues_of(track: &SourceTrack) -> Vec<Cue> {
    let mut seen = HashSet::new();
    track.cues.iter().flatten().filter_map(|cue| {
        // Kinds 1 to 3 are A to C, 4 is the active loop, 5 on are D on.
        let slot = match cue.kind { 1..=3 => cue.kind, 5..=9 => cue.kind - 1, _ => return None };
        let code = if cue.color_code == 0 { cue.default_colour.unwrap_or(0) } else { cue.color_code };
        Some(Cue {
            index: slot - 1,
            start_ms: cue.time_ms,
            end_ms: cue.loop_time_ms.filter(|end| *end > cue.time_ms),
            rgb: tag_write::nearest_colour(rbl_anlz::cues::export_colour(code, u32::from(slot))),
            // Each is NUL-terminated in the tag.
            name: cue.comment.replace('\0', ""),
        })
    }).filter(|cue| seen.insert((cue.index, cue.end_ms.is_some()))).collect()
}

fn grid_of(track: &SourceTrack) -> Vec<GridPoint> {
    let Some(anlz) = track.analysis_source.as_deref().and_then(|dat| rbl_anlz::Anlz::read(dat).ok()) else { return Vec::new() };
    let beats: Vec<Beat> = anlz.beat_grid().into_iter().flatten().filter_map(|beat| {
        Some(Beat { ms: beat.time_ms, number: u8::try_from(beat.beat_number).ok()?, bpm_x100: beat.tempo_x100 })
    }).collect();
    tag_write::grid_of(&beats)
}

fn modified(meta: &std::fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_secs())
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 { return Ok(hasher.finalize().to_hex().to_string()); }
        hasher.update(&buffer[..read]);
    }
}

impl Copied {
    /// Whether the file is still what this app wrote. Its time alone is not
    /// proof it changed: a FAT drive's times move with the time zone.
    fn is_untouched(&self, root: &Path) -> std::io::Result<bool> {
        let at = root.join(&self.path);
        let meta = std::fs::metadata(&at)?;
        Ok(meta.len() == self.size && (modified(&meta) == self.modified || hash_file(&at)? == self.hash))
    }
}

/// A free name for `track`'s copy, relative to the stick's root.
fn free_path(root: &Path, track: &SourceTrack, receipt: &Receipt) -> Option<String> {
    let name = track.source_path.file_name()?.to_string_lossy().into_owned();
    // The names an export gives artists, albums and files, FAT-safe.
    let placed = rbl_export::device_import::candidate(Path::new(""), &track.artist, &track.album, &name);
    let folder = Path::new(FOLDER).join(placed.parent()?.strip_prefix("Contents").ok()?);
    let name = placed.file_name()?.to_string_lossy().into_owned();
    (0..10_000).map(|n| if n == 0 { name.clone() } else { rbl_export::device_import::numbered(&name, n) }).map(|name| folder.join(name)).find_map(|at| {
        let path = at.to_str()?.replace('\\', "/");
        let claimed = receipt.tracks.values().any(|copied| copied.path.eq_ignore_ascii_case(&path));
        (!claimed && root.join(&at).symlink_metadata().is_err()).then_some(path)
    })
}

/// Not `std::fs::copy`, which would also copy a read-only flag, and the tags
/// could then not be written.
fn copy_bytes(from: &Path, to: &Path) -> std::io::Result<()> {
    std::io::copy(&mut std::fs::File::open(from)?, &mut std::fs::File::create(to)?).map(drop)
}

/// Copies `from` to `path` on the stick, checked by reading it back, replacing
/// what is there only when `replace` says it is ours.
fn put(root: &Path, from: &Path, path: &str, replace: bool) -> std::io::Result<Copied> {
    let to = root.join(path);
    let folder = to.parent().ok_or_else(|| std::io::Error::other("a copy needs a folder"))?;
    rbl_core::durable::create_dir_all(folder)?;
    let mut part = tempfile::Builder::new().prefix(".rbx-serato-").suffix(".part").tempfile_in(folder)?;
    std::io::copy(&mut std::fs::File::open(from)?, part.as_file_mut())?;
    part.as_file_mut().flush()?;
    rbl_core::durable::flush(part.as_file())?;
    let hash = hash_file(from)?;
    if hash_file(part.path())? != hash { return Err(std::io::Error::other("the copy did not match")); }
    if replace { part.into_temp_path().persist(&to)?; } else { rbl_core::durable::persist_new(part.into_temp_path(), &to)?; }
    rbl_core::durable::sync_dir(folder)?;
    let meta = std::fs::metadata(&to)?;
    Ok(Copied { path: path.to_owned(), size: meta.len(), modified: modified(&meta), hash, recipe: String::new() })
}

/// What a track's step of the export came to.
enum Step {
    /// The copy is as it should be already.
    Same,
    /// Its tags or audio were changed on the stick since. Kept.
    Edited,
    Added,
    Updated,
}

/// Puts one track on the stick, or finds it there. `Ok(Err(..))` is a track to
/// leave out; an outer error stops the export.
fn place(root: &Path, track: &SourceTrack, key: &str, receipt: &mut Receipt, warnings: &mut Vec<ExportWarning>) -> std::io::Result<(String, Step)> {
    let meta = std::fs::metadata(&track.source_path)?;
    let (cues, grid) = (cues_of(track), grid_of(track));
    let recipe = blake3::hash(format!("{TAGS_VERSION} {} {} {cues:?} {grid:?} {}", meta.len(), modified(&meta), track.source_path.display()).as_bytes()).to_hex().to_string();
    let held = receipt.tracks.get(key).filter(|copied| root.join(&copied.path).is_file()).cloned();
    if let Some(copied) = &held {
        if !copied.is_untouched(root)? { return Ok((copied.path.clone(), Step::Edited)); }
        if copied.recipe == recipe { return Ok((copied.path.clone(), Step::Same)); }
    }

    let extension = track.source_path.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let tagged = tempfile::Builder::new().prefix("rbxport-serato-").suffix(&extension).tempfile()?.into_temp_path();
    copy_bytes(&track.source_path, &tagged)?;
    if let Err(error) = tag_write::write(&tagged, &cues, &grid) {
        // The track still plays without them.
        copy_bytes(&track.source_path, &tagged)?;
        warnings.push(ExportWarning { track_id: track.id, title: track.title.clone(), reason: "serato-tags".into(), detail: Some(error.to_string()) });
    }
    let path = match &held {
        Some(copied) => copied.path.clone(),
        None => free_path(root, track, receipt).ok_or_else(|| std::io::Error::other("no free name for the file"))?,
    };
    let copied = Copied { recipe, ..put(root, &tagged, &path, held.is_some())? };
    receipt.tracks.insert(key.to_owned(), copied);
    Ok((path, if held.is_some() { Step::Updated } else { Step::Added }))
}

fn export(
    root: &Path, tracks: &[SourceTrack], playlists: &[SourcePlaylist], db_id: u64,
    check: &dyn Fn() -> AppResult<()>, progress: &mut dyn FnMut(usize, &str),
) -> AppResult<ExportReportDto> {
    // Read first: a library that cannot be read is not added to.
    let database = root.join("_Serato_/database V2");
    let existing = match std::fs::read(&database) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(stick_error(&error)),
    };
    write::database(existing.as_deref(), &[]).map_err(|e| library_error(&e))?;

    let mut receipt = Receipt::load(root)?;
    let mut report = ExportReportDto {
        up_to_date: false, kept_existing: 0, converted: 0, warnings: Vec::new(), tracks: 0, playlists: 0, bytes_copied: 0, analysis_files: 0,
        reused: 0, removed: 0, tracks_added: 0, tracks_updated: 0, playlists_added: 0, playlists_removed: 0, skipped: Vec::new(), failed: Vec::new(), verified: false,
    };
    let mut listings: Vec<Option<Listing>> = Vec::with_capacity(tracks.len());
    let copied = copy_all(root, tracks, db_id, check, progress, &mut receipt, &mut report, &mut listings);
    // Also when it stopped: the next export then finds these copies.
    let saved = receipt.save(root);
    copied?;
    saved?;
    check()?;
    progress(tracks.len(), "");
    write_library(root, existing.as_deref(), &listings, playlists, db_id, &mut receipt, &mut report)?;
    receipt.save(root)?;
    Ok(report)
}

#[allow(clippy::too_many_arguments, reason = "the export's inputs and what it fills in")]
fn copy_all(
    root: &Path, tracks: &[SourceTrack], db_id: u64, check: &dyn Fn() -> AppResult<()>, progress: &mut dyn FnMut(usize, &str),
    receipt: &mut Receipt, report: &mut ExportReportDto, listings: &mut Vec<Option<Listing>>,
) -> AppResult<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|at| u32::try_from(at.as_secs()).ok()).unwrap_or(0);
    for (at, track) in tracks.iter().enumerate() {
        check()?;
        progress(at, &track.title);
        // The user's own file, already on this stick: listed, never tagged.
        let own = track.source_path.strip_prefix(root).ok().filter(|_| track.source_path.is_file()).and_then(Path::to_str).map(|p| p.replace('\\', "/"));
        let placed = match own {
            Some(path) => Ok((path, Step::Same)),
            None => place(root, track, &format!("{db_id}:{}:{}", track.id, if track.id == 0 { track.source_path.to_string_lossy() } else { "".into() }), receipt, &mut report.warnings),
        };
        let (path, step) = match placed {
            Ok(placed) => placed,
            Err(error) => {
                // The stick gone or full ends it; one bad file does not.
                check()?;
                if error.kind() == std::io::ErrorKind::StorageFull { return Err(stick_error(&error)); }
                if track.source_path.is_file() { report.failed.push(format!("{}: {error}", track.title)); } else { report.skipped.push(track.title.clone()); }
                listings.push(None);
                continue;
            }
        };
        let refresh = matches!(step, Step::Updated);
        match step {
            Step::Same => report.reused += 1,
            Step::Edited => { report.reused += 1; report.kept_existing += 1; }
            Step::Added => report.tracks_added += 1,
            Step::Updated => report.tracks_updated += 1,
        }
        if matches!(step, Step::Added | Step::Updated) {
            report.bytes_copied += std::fs::metadata(root.join(&path)).map_or(0, |m| m.len());
            if (report.tracks_added + report.tracks_updated) as usize % SAVE_EVERY == 0 { receipt.save(root)?; }
        }
        listings.push(Some(Listing { refresh, track: Track {
            path, title: track.title.clone(), artist: track.artist.clone(), album: track.album.clone(), genre: track.genre.clone(),
            comment: track.comment.clone(), label: track.label.clone(), key: track.key.clone(), bpm_x100: track.bpm_x100,
            duration_sec: u32::from(track.duration_sec), added: now,
        } }));
    }
    Ok(())
}

fn write_library(
    root: &Path, existing: Option<&[u8]>, listings: &[Option<Listing>], playlists: &[SourcePlaylist], db_id: u64,
    receipt: &mut Receipt, report: &mut ExportReportDto,
) -> AppResult<()> {
    let folder = root.join("_Serato_");
    let crates = folder.join("Subcrates");
    rbl_core::durable::create_dir_all(&crates).map_err(|e| stick_error(&e))?;
    let database = folder.join("database V2");
    let all: Vec<Listing> = listings.iter().flatten().cloned().collect();
    let new = write::database(existing, &all).map_err(|e| library_error(&e))?;
    if existing != Some(new.as_slice()) {
        // Serato's own, as it was before this app first added to it.
        let backup = folder.join("database V2.before-rbxport");
        if let Some(before) = existing.filter(|_| receipt.crates.is_empty() && !backup.exists()) {
            rbl_core::durable::write(&backup, before).map_err(|e| stick_error(&e))?;
        }
        rbl_core::durable::write(&database, &new).map_err(|e| stick_error(&e))?;
    }

    let mut expected: Vec<(String, Vec<String>)> = Vec::new();
    for playlist in playlists {
        let mut seen = HashSet::new();
        let paths: Vec<String> = playlist.track_indices.iter().filter_map(|&at| listings.get(at)?.as_ref())
            .map(|l| l.track.path.clone()).filter(|path| seen.insert(path.clone())).collect();
        let key = format!("{db_id}:{}:{}", playlist.id, playlist.history_id);
        let file = crate_file(playlists, playlist, &key, receipt);
        let at = crates.join(&file);
        let before = receipt.crates.get(&key).filter(|written| written.file == file).map(|written| written.tracks.clone()).unwrap_or_default();
        let old = match std::fs::read(&at) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(stick_error(&error)),
        };
        let new = match &old {
            Some(bytes) => write::update_crate(bytes, &before, &paths).map_err(|e| library_error(&e))?,
            None => write::new_crate(&paths),
        };
        if old.as_ref() != Some(&new) { rbl_core::durable::write(&at, &new).map_err(|e| stick_error(&e))?; }
        if !playlist.folder {
            report.playlists += 1;
            if old.is_none() { report.playlists_added += 1; }
        }
        expected.push((file.clone(), paths.clone()));
        receipt.crates.insert(key, CrateWritten { file, tracks: paths });
    }
    report.tracks = count(all.len());
    report.verified = reads_back(root, &all, &expected);
    report.up_to_date = report.verified && report.tracks_added + report.tracks_updated == 0 && existing == Some(new.as_slice()) && report.playlists_added == 0;
    Ok(())
}

/// The crate file for `playlist`: its folders' names and its own. Two
/// playlists of one name in one folder get numbers.
fn crate_file(playlists: &[SourcePlaylist], playlist: &SourcePlaylist, key: &str, receipt: &Receipt) -> String {
    let mut levels = vec![playlist.name.clone()];
    let mut above = playlist.parent_id;
    // Bounded, in case a damaged tree goes in a circle.
    for _ in 0..16 {
        let Some(parent) = playlists.iter().find(|p| p.folder && p.id != 0 && p.id == above) else { break };
        levels.insert(0, parent.name.clone());
        above = parent.parent_id;
    }
    let mut n = 1;
    loop {
        let file = write::crate_file_name(&levels.iter().map(String::as_str).collect::<Vec<_>>());
        if !receipt.crates.iter().any(|(other, written)| other != key && written.file.eq_ignore_ascii_case(&file)) { return file; }
        n += 1;
        if let Some(name) = levels.last_mut() { *name = format!("{} ({n})", playlist.name.chars().take(50).collect::<String>()); }
    }
}

/// Whether the library on the stick, read as any other, lists every track and
/// crate just written, and the files are there.
fn reads_back(root: &Path, listings: &[Listing], crates: &[(String, Vec<String>)]) -> bool {
    let Ok(Some(found)) = library::read(root) else { return false };
    let known: HashSet<&str> = found.tracks.iter().map(|t| t.path.as_str()).collect();
    listings.iter().all(|l| known.contains(l.track.path.as_str()) && root.join(&l.track.path).is_file())
        && crates.iter().all(|(file, paths)| {
            let name = file.trim_end_matches(".crate").rsplit("%%").next().unwrap_or_default();
            found.crates.iter().any(|c| c.name == name && c.tracks.starts_with(paths))
        })
}

#[cfg(test)]
#[path = "serato_export_tests.rs"]
mod tests;
