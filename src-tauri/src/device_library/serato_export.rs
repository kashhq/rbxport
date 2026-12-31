//! Export Playlist and Export Track for Serato: copies of the tracks with their
//! hot cues, loops and grid in Serato's own tags, and a crate for a playlist.
//!
//! Everything goes beside what the stick holds. The copies have a folder of
//! their own, so a rekordbox sync of the same stick never touches them, and
//! nothing here deletes a file. The collection's files are only read: tags go
//! into a temporary copy on the computer, which is then copied to the stick.
//!
//! A child of `commands.rs`, for its export reservation and selection.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rbl_export::{ExportWarning, SourcePlaylist, SourceTrack};
use rbl_serato::library::{self, Track};
use rbl_serato::tag_write;
use rbl_serato::tags::{self, Beat, Cue, GridPoint};
use rbl_serato::write::{self, Listing, Refresh};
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
const TAGS_VERSION: u32 = 2;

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
    /// The copy this one was to replace. The receipt is saved before the copy
    /// is made, so after a stop the file is one or the other, and ours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<String>,
    /// What stands for the cues and for the grid it was given: two of each
    /// while the copy is being replaced, none from version 1 of the tags.
    #[serde(default)]
    cues: Vec<String>,
    #[serde(default)]
    grid: Vec<String>,
    /// Serato, or its user, has changed the file since it was first copied, so
    /// it is updated as it is and not from the source.
    #[serde(default)]
    touched: bool,
    /// Its cues are the user's.
    #[serde(default)]
    kept: bool,
}

/// What a file on the stick is, next to what was recorded of it.
enum Found {
    Ours,
    Replaced,
    /// With the hash it has now.
    Edited(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CrateWritten {
    file: String,
    /// The name it was asked for under; [`file`](Self::file) can have a number.
    asked: String,
    /// What this app last listed in it.
    tracks: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Receipt {
    tracks: BTreeMap<String, Copied>,
    crates: BTreeMap<String, CrateWritten>,
    /// The stick's database has this app's tracks in it, so it is no longer
    /// "as first found". A receipt from before this field has a crate instead.
    #[serde(default)]
    listed: bool,
}

impl Receipt {
    fn load(root: &Path) -> AppResult<Self> {
        match std::fs::read(root.join(FOLDER).join(RECEIPT)) {
            Ok(bytes) => {
                let mut receipt: Self = serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                    // Without it every track is copied again beside the old
                    // one, which only costs space.
                    tracing::warn!(%error, "the Serato export's record on the stick cannot be read");
                    Self::default()
                });
                // The stick may come from anyone: nothing outside our folders.
                let plain = |path: &str| Path::new(path).components().all(|part| matches!(part, std::path::Component::Normal(_)));
                receipt.tracks.retain(|_, copied| plain(&copied.path) && Path::new(&copied.path).starts_with(FOLDER));
                receipt.crates.retain(|_, written| plain(&written.file) && !written.file.contains(['/', '\\']));
                Ok(receipt)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(stick_error(&error)),
        }
    }

    fn save(&self, root: &Path) -> std::io::Result<()> {
        rbl_core::durable::create_dir_all(root.join(FOLDER))?;
        rbl_core::durable::write(&root.join(FOLDER).join(RECEIPT), &serde_json::to_vec(self)?)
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

/// A name as a FAT or exFAT drive compares it.
fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.nfc().collect::<String>().to_lowercase()
}

/// What an export was asked for.
enum Asked {
    /// What `export_playlist` takes.
    Playlist(String),
    /// Content ids, listed in no crate.
    Tracks(Vec<String>),
}

/// Export Playlist for Serato.
#[tauri::command]
pub async fn export_playlist_to_serato<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: State<'_, Arc<AppState>>, playlist: String, destination: String,
) -> AppResult<ExportReportDto> {
    run(app, &state, "export_playlist_to_serato", Asked::Playlist(playlist), destination).await
}

/// Export Track for Serato: the tracks join the stick's library, in no crate.
#[tauri::command]
pub async fn export_tracks_to_serato<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: State<'_, Arc<AppState>>, tracks: Vec<String>, destination: String,
) -> AppResult<ExportReportDto> {
    run(app, &state, "export_tracks_to_serato", Asked::Tracks(tracks), destination).await
}

fn select(state: &AppState, library: &rbl_index::Library, share: &Path, asked: Asked) -> AppResult<ExportSelection> {
    let (mut playlists, mut histories, mut loose) = (Vec::new(), Vec::new(), Vec::new());
    match asked {
        Asked::Playlist(playlist) => match playlist.strip_prefix(HISTORY_EXPORT_PREFIX) {
            Some(id) => histories.push(id.parse().map_err(|_| AppError::new(ErrorKind::NotFound, "That history is not in the library."))?),
            None => playlists.push(playlist),
        },
        Asked::Tracks(tracks) => loose.extend(tracks.iter().filter_map(|id| id.parse::<u64>().ok())),
    }
    let selection = ExportSelection::from_sources(state, library, share, &playlists, &histories, &loose, false)?;
    // Ids the library does not know are left out without a word.
    if selection.tracks.is_empty() && selection.playlists.is_empty() { return Err(AppError::new(ErrorKind::NotFound, "Those tracks are not in the library.")); }
    Ok(selection)
}

async fn run<R: tauri::Runtime>(
    app: tauri::AppHandle<R>, state: &Arc<AppState>, command: &'static str, asked: Asked, destination: String,
) -> AppResult<ExportReportDto> {
    let library = state.library()?;
    let share = state.share_root();
    let state = Arc::clone(state);
    let done = app.clone();
    let report = blocking(command, move || {
        if is_serato_running() { return Err(AppError::new(ErrorKind::ReadOnly, "Quit Serato before exporting to this USB.")); }
        let root = Path::new(&destination);
        let reservation = reserve_export(&app, root, None)?;
        let selection = select(&state, &library, &share, asked)?;
        let result = export(root, &selection.tracks, &selection.playlists, selection.sync.db_id, &|| reservation.check(root), &is_serato_running, &mut |at, title| {
            // From here on it is seconds, and stopping would leave it half listed.
            if at == selection.tracks.len() { set_export_stage(&app, root, "writing"); } else { progress(&reservation, "copying", at, selection.tracks.len(), title); }
        });
        match &result {
            Ok(report) => {
                progress(&reservation, "done", selection.tracks.len(), selection.tracks.len(), "");
                tracing::info!(command, device = %root.display(), tracks = report.tracks, added = report.tracks_added, updated = report.tracks_updated, kept = report.kept_existing, failed = report.failed.len(), "exported for Serato");
            }
            Err(error) => {
                tracing::warn!(command, device = %root.display(), %error, detail = error.detail.as_deref().unwrap_or(""), "the Serato export stopped");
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
    /// Reads the file, unless it is `wanted` as it is and its size and time
    /// match. Those prove nothing before replacing it: a tag edit can keep the
    /// size, and FAT times are 2 seconds apart and move with the time zone.
    fn find(&self, root: &Path, wanted: bool) -> std::io::Result<Found> {
        let at = root.join(&self.path);
        let meta = std::fs::metadata(&at)?;
        if wanted && self.modified != 0 && meta.len() == self.size && modified(&meta) == self.modified { return Ok(Found::Ours); }
        let hash = hash_file(&at)?;
        Ok(if hash == self.hash { Found::Ours } else if self.was.as_ref() == Some(&hash) { Found::Replaced } else { Found::Edited(hash) })
    }
}

/// A free name for `track`'s copy, relative to the stick's root.
fn free_path(root: &Path, track: &SourceTrack, key: &str, receipt: &Receipt) -> Option<String> {
    let name = track.source_path.file_name()?.to_string_lossy().into_owned();
    // The names an export gives artists, albums and files, FAT-safe.
    let placed = rbl_export::device_import::candidate(Path::new(""), &track.artist, &track.album, &name);
    let folder = Path::new(FOLDER).join(placed.parent()?.strip_prefix("Contents").ok()?);
    let name = placed.file_name()?.to_string_lossy().into_owned();
    let taken: HashSet<String> = receipt.tracks.iter().filter(|(other, _)| *other != key).map(|(_, copied)| folded(&copied.path)).collect();
    (0..10_000).map(|n| if n == 0 { name.clone() } else { rbl_export::device_import::numbered(&name, n) }).map(|name| folder.join(name)).find_map(|at| {
        let path = at.to_str()?.replace('\\', "/");
        let claimed = taken.contains(&folded(&path));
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
fn put(root: &Path, from: &Path, path: &str, hash: &str, replace: bool) -> std::io::Result<std::fs::Metadata> {
    let to = root.join(path);
    let folder = to.parent().ok_or_else(|| std::io::Error::other("a copy needs a folder"))?;
    rbl_core::durable::create_dir_all(folder)?;
    let mut part = tempfile::Builder::new().prefix(".rbx-serato-").suffix(".part").tempfile_in(folder)?;
    std::io::copy(&mut std::fs::File::open(from)?, part.as_file_mut())?;
    part.as_file_mut().flush()?;
    rbl_core::durable::flush(part.as_file())?;
    if hash_file(part.path())? != hash { return Err(std::io::Error::other("the copy did not match")); }
    if replace { part.into_temp_path().persist(&to)?; } else { rbl_core::durable::persist_new(part.into_temp_path(), &to)?; }
    rbl_core::durable::sync_dir(folder)?;
    std::fs::metadata(&to)
}

/// What a track's step of the export came to.
enum Step {
    /// The copy is as it should be already.
    Same,
    /// Its cues were changed on the stick since. Kept.
    Edited,
    Added,
    Updated,
}

/// The copy a receipt has of `key`, when it is still there.
fn held(root: &Path, key: &str, receipt: &Receipt) -> Option<Copied> {
    receipt.tracks.get(key).filter(|copied| root.join(&copied.path).is_file()).cloned()
}

/// Where a track is on the stick, and what its step of the export came to.
struct Placed {
    path: String,
    step: Step,
    refresh: Refresh,
    /// Its grid is ours, and so locked.
    locked: bool,
}

/// What stands for cues when a copy is compared with what was written: all
/// that can be set in Serato. A loop's colour cannot [ASSUME], so it is left out.
fn cue_mark(cues: &[Cue]) -> String {
    let mut all: Vec<String> = cues.iter().map(|cue| {
        format!("{} {} {:?} {:?} {:?}", cue.index, cue.start_ms, cue.end_ms, cue.end_ms.is_none().then_some(cue.rgb), cue.name)
    }).collect();
    all.sort();
    blake3::hash(all.join("\n").as_bytes()).to_hex().to_string()
}

fn grid_mark(grid: &[GridPoint]) -> String {
    let all: Vec<String> = grid.iter().map(|point| format!("{:.3} {:.2} {:?}", point.seconds, point.bpm, point.beats)).collect();
    blake3::hash(all.join("\n").as_bytes()).to_hex().to_string()
}

fn temporary(from: &Path) -> std::io::Result<tempfile::TempPath> {
    let extension = from.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let copy = tempfile::Builder::new().prefix("rbxport-serato-").suffix(&extension).tempfile()?.into_temp_path();
    copy_bytes(from, &copy)?;
    Ok(copy)
}

fn untagged(track: &SourceTrack, error: &rbl_serato::Error) -> ExportWarning {
    ExportWarning { track_id: track.id, title: track.title.clone(), reason: "serato-tags".into(), detail: Some(error.to_string()) }
}

/// The track as a new copy has it.
fn fresh(track: &SourceTrack, cues: &[Cue], grid: &[GridPoint], warnings: &mut Vec<ExportWarning>) -> std::io::Result<tempfile::TempPath> {
    let tagged = temporary(&track.source_path)?;
    // With no hot cue of its own, the file's own Serato cues stay.
    if let Err(error) = tag_write::write(&tagged, (!cues.is_empty()).then_some(cues), grid) {
        // The track still plays without them.
        copy_bytes(&track.source_path, &tagged)?;
        warnings.push(untagged(track, &error));
    }
    Ok(tagged)
}

/// Replaces the copy the receipt has of `key` with `tagged`, or adds it. The
/// receipt is saved first and then says both what is there and what will be.
fn swap(root: &Path, key: &str, tagged: &Path, replace: bool, mut new: Copied, old: Option<&Copied>, receipt: &mut Receipt) -> std::io::Result<()> {
    let marks = (new.cues.clone(), new.grid.clone());
    if let Some(old) = old {
        new.cues.extend(old.cues.iter().cloned());
        new.grid.extend(old.grid.iter().cloned());
    }
    (new.size, new.modified) = (0, 0);
    receipt.tracks.insert(key.to_owned(), new.clone());
    receipt.save(root)?;
    let meta = put(root, tagged, &new.path, &new.hash, replace)?;
    (new.size, new.modified, new.was) = (meta.len(), modified(&meta), None);
    (new.cues, new.grid) = marks;
    receipt.tracks.insert(key.to_owned(), new);
    Ok(())
}

/// Puts one track on the stick, or finds it there.
fn place(root: &Path, track: &SourceTrack, key: &str, receipt: &mut Receipt, warnings: &mut Vec<ExportWarning>) -> std::io::Result<Placed> {
    let meta = std::fs::metadata(&track.source_path)?;
    let (cues, grid) = (cues_of(track), grid_of(track));
    let recipe = blake3::hash(format!("{TAGS_VERSION} {} {} {cues:?} {grid:?} {}", meta.len(), modified(&meta), track.source_path.display()).as_bytes()).to_hex().to_string();
    // A source of another type is another file: its name would be wrong.
    let kind = |path: &Path| path.extension().map(std::ffi::OsStr::to_ascii_lowercase);
    let held = held(root, key, receipt).filter(|copied| kind(Path::new(&copied.path)) == kind(&track.source_path));
    let mut was = None;
    if let Some(copied) = &held {
        let now = match copied.find(root, copied.recipe == recipe)? {
            Found::Ours if copied.recipe == recipe => {
                let step = if copied.kept { Step::Edited } else { Step::Same };
                return Ok(Placed { path: copied.path.clone(), step, refresh: Refresh::Nothing, locked: !grid.is_empty() });
            }
            Found::Ours => copied.hash.clone(),
            Found::Replaced => copied.was.clone().unwrap_or_default(),
            Found::Edited(hash) => return retag(root, track, key, (&cues, &grid), recipe, (copied, hash), receipt, warnings),
        };
        if copied.touched { return retag(root, track, key, (&cues, &grid), recipe, (copied, now), receipt, warnings); }
        was = Some(now);
    }

    let tagged = fresh(track, &cues, &grid, warnings)?;
    let path = match &held {
        Some(copied) => copied.path.clone(),
        None => free_path(root, track, key, receipt).ok_or_else(|| std::io::Error::other("no free name for the file"))?,
    };
    let tags = tags::read(&tagged).unwrap_or_default();
    let new = Copied {
        path: path.clone(), hash: hash_file(&tagged)?, recipe, was, cues: vec![cue_mark(&tags.cues)], grid: vec![grid_mark(&tags.grid)], ..Copied::default()
    };
    swap(root, key, &tagged, held.is_some(), new, held.as_ref(), receipt)?;
    let step = if held.is_some() { Step::Updated } else { Step::Added };
    Ok(Placed { path, step, refresh: Refresh::All, locked: tags.locked })
}

/// Brings a copy that changed on the stick up to date. Analysing a track in
/// Serato is enough to change it, so what matters is whose cues and grid it
/// has: ours are updated, the user's stay. It is done in the copy as it is
/// now, which keeps all else Serato put there. `held` is the copy as recorded,
/// and the hash of the file.
#[allow(clippy::too_many_arguments, reason = "`place`'s inputs and what it found")]
fn retag(
    root: &Path, track: &SourceTrack, key: &str, (cues, grid): (&[Cue], &[GridPoint]), recipe: String,
    held: (&Copied, String), receipt: &mut Receipt, warnings: &mut Vec<ExportWarning>,
) -> std::io::Result<Placed> {
    let (copied, now) = held;
    let at = root.join(&copied.path);
    let left = || Placed { path: copied.path.clone(), step: Step::Edited, refresh: Refresh::Nothing, locked: false };
    let Ok(there) = tags::read(&at) else { return Ok(left()) };
    let (its_cues, its_grid) = (cue_mark(&there.cues), grid_mark(&there.grid));
    let accept = |hash: String, kept: bool, receipt: &mut Receipt| -> std::io::Result<()> {
        let meta = std::fs::metadata(&at)?;
        receipt.tracks.insert(key.to_owned(), Copied { hash, size: meta.len(), modified: modified(&meta), was: None, touched: true, kept, ..copied.clone() });
        Ok(())
    };
    // Unless a stop came before the file was replaced, there is nothing new.
    if copied.recipe == recipe && copied.was.as_ref() != Some(&now) {
        let kept = !copied.cues.contains(&its_cues);
        accept(now, kept, receipt)?;
        let step = if kept { Step::Edited } else { Step::Same };
        return Ok(Placed { step, ..left() });
    }

    let fresh = fresh(track, cues, grid, warnings)?;
    let Ok(wanted) = tags::read(&fresh) else { return Ok(left()) };
    // Another recording: these cues would not fit the one that is there.
    if there.duration_ms.abs_diff(wanted.duration_ms) > 100 { return Ok(left()); }
    let (new_cues, new_grid) = (cue_mark(&wanted.cues), grid_mark(&wanted.grid));
    // Version 1 did not record the cues. When all that are there are wanted
    // too, writing the wanted ones loses none.
    let all_wanted = copied.cues.is_empty() && there.cues.iter().all(|cue| wanted.cues.iter().any(|new| cue_mark(std::slice::from_ref(new)) == cue_mark(std::slice::from_ref(cue))));
    let keep_cues = its_cues != new_cues && !copied.cues.contains(&its_cues) && !all_wanted;
    // Nor the grid, which it left unlocked. Then, and where the copy was given
    // no grid, one that is not locked is Serato's analysis.
    let given_none = copied.grid.is_empty() || copied.grid.contains(&grid_mark(&[]));
    let keep_grid = its_grid != new_grid && !copied.grid.contains(&its_grid) && (!given_none || there.locked);
    let tagged = temporary(&at)?;
    let grid = if keep_grid || (its_grid == new_grid && there.locked) { &[] } else { grid };
    if let Err(error) = tag_write::write(&tagged, (!keep_cues && its_cues != new_cues).then_some(&wanted.cues), grid) {
        warnings.push(untagged(track, &error));
        return Ok(left());
    }
    let hash = hash_file(&tagged)?;
    let new = Copied {
        path: copied.path.clone(), recipe, was: Some(now.clone()), touched: true, kept: keep_cues,
        cues: if keep_cues { copied.cues.clone() } else { vec![new_cues] },
        grid: if keep_grid { copied.grid.clone() } else { vec![new_grid] },
        hash: hash.clone(), size: 0, modified: 0,
    };
    if hash == now {
        let meta = std::fs::metadata(&at)?;
        receipt.tracks.insert(key.to_owned(), Copied { size: meta.len(), modified: modified(&meta), was: None, ..new });
        return Ok(Placed { step: if keep_cues { Step::Edited } else { Step::Same }, ..left() });
    }
    // Serato may have been opened since the export began.
    if hash_file(&at)? != now { return Ok(left()); }
    swap(root, key, &tagged, true, new, Some(copied), receipt)?;
    Ok(Placed { step: Step::Updated, refresh: if keep_grid { Refresh::Nothing } else { Refresh::Grid }, locked: !keep_grid && !wanted.grid.is_empty(), ..left() })
}

fn read_database(root: &Path) -> AppResult<Option<Vec<u8>>> {
    match std::fs::read(root.join("_Serato_/database V2")) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(stick_error(&error)),
    }
}

fn export(
    root: &Path, tracks: &[SourceTrack], playlists: &[SourcePlaylist], db_id: u64,
    check: &dyn Fn() -> AppResult<()>, serato_open: &dyn Fn() -> bool, progress: &mut dyn FnMut(usize, &str),
) -> AppResult<ExportReportDto> {
    // Read first: a library that cannot be read is not added to.
    write::database(read_database(root)?.as_deref(), &[]).map_err(|e| library_error(&e))?;
    let mut receipt = Receipt::load(root)?;
    for playlist in playlists {
        let Some(written) = receipt.crates.get(&crate_key(db_id, playlist)) else { continue };
        if let Ok(bytes) = std::fs::read(root.join(CRATES).join(&written.file)) { library::read_crate(&bytes).map_err(|e| library_error(&e))?; }
    }
    let mut report = ExportReportDto {
        up_to_date: false, kept_existing: 0, converted: 0, warnings: Vec::new(), tracks: 0, playlists: 0, bytes_copied: 0, analysis_files: 0,
        reused: 0, removed: 0, tracks_added: 0, tracks_updated: 0, playlists_added: 0, playlists_removed: 0, skipped: Vec::new(), failed: Vec::new(), verified: false,
    };
    let mut listings: Vec<Option<Listing>> = Vec::with_capacity(tracks.len());
    let copied = copy_all(root, tracks, db_id, check, progress, &mut receipt, &mut report, &mut listings);
    // Also when it stopped: the next export then finds these copies.
    let saved = receipt.save(root);
    copied?;
    saved.map_err(|e| stick_error(&e))?;
    check()?;
    // Copying can take long enough for someone to open it.
    if serato_open() { return Err(AppError::new(ErrorKind::ReadOnly, "Serato was opened during the export. Quit it and export again; the tracks already copied are kept.")); }
    progress(tracks.len(), "");
    write_library(root, &listings, playlists, db_id, &mut receipt, &mut report)?;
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
        let key = format!("{db_id}:{}:{}", track.id, if track.id == 0 { track.source_path.to_string_lossy() } else { "".into() });
        let placed = match own {
            Some(path) => Ok(Placed { path, step: Step::Same, refresh: Refresh::Nothing, locked: false }),
            None => place(root, track, &key, receipt, &mut report.warnings),
        };
        let Placed { path, step, refresh, locked } = match placed {
            Ok(placed) => placed,
            Err(error) => {
                // The stick gone or full ends it; one bad file does not.
                check()?;
                if error.kind() == std::io::ErrorKind::StorageFull { return Err(stick_error(&error)); }
                if track.source_path.is_file() { report.failed.push(format!("{}: {error}", track.title)); } else { report.skipped.push(track.title.clone()); }
                // Its last copy still plays, so it stays in the crate.
                let Some(copied) = held(root, &key, receipt) else { listings.push(None); continue };
                Placed { path: copied.path, step: Step::Same, refresh: Refresh::Nothing, locked: false }
            }
        };
        match step {
            Step::Same => report.reused += 1,
            Step::Edited => { report.reused += 1; report.kept_existing += 1; }
            Step::Added => report.tracks_added += 1,
            Step::Updated => report.tracks_updated += 1,
        }
        if matches!(step, Step::Added | Step::Updated) {
            report.bytes_copied += std::fs::metadata(root.join(&path)).map_or(0, |m| m.len());
        }
        listings.push(Some(Listing { refresh, locked, track: Track {
            path, title: track.title.clone(), artist: track.artist.clone(), album: track.album.clone(), genre: track.genre.clone(),
            comment: track.comment.clone(), label: track.label.clone(), key: track.key.clone(), bpm_x100: track.bpm_x100,
            duration_sec: u32::from(track.duration_sec), added: now,
        } }));
    }
    Ok(())
}

const CRATES: &str = "_Serato_/Subcrates";

fn crate_key(db_id: u64, playlist: &SourcePlaylist) -> String {
    format!("{db_id}:{}:{}", playlist.id, playlist.history_id)
}

fn write_library(
    root: &Path, listings: &[Option<Listing>], playlists: &[SourcePlaylist], db_id: u64, receipt: &mut Receipt, report: &mut ExportReportDto,
) -> AppResult<()> {
    let crates = root.join(CRATES);
    rbl_core::durable::create_dir_all(&crates).map_err(|e| stick_error(&e))?;
    let write_file = |at: &Path, bytes: &[u8]| rbl_core::durable::write(at, bytes).map_err(|e| stick_error(&e));
    let database = root.join("_Serato_/database V2");
    let existing = read_database(root)?;
    let all: Vec<Listing> = listings.iter().flatten().cloned().collect();
    let new = write::database(existing.as_deref(), &all).map_err(|e| library_error(&e))?;
    let mut changed = existing.as_ref() != Some(&new);
    if changed {
        // Serato's own, as it was before this app first added to it.
        let backup = root.join("_Serato_/database V2.before-rbxport");
        if let Some(before) = existing.filter(|_| !receipt.listed && receipt.crates.is_empty() && !backup.exists()) { write_file(&backup, &before)?; }
        write_file(&database, &new)?;
    }
    receipt.listed = true;
    let mut written = vec![(database, new)];

    for playlist in playlists {
        let asked = write::crate_file_name(&levels(playlists, playlist).iter().map(String::as_str).collect::<Vec<_>>());
        if playlist.folder {
            // It lists nothing itself, so one already there does as well.
            let at = crates.join(&asked);
            if !at.exists() { write_file(&at, &write::new_crate(&[]))?; changed = true; }
            continue;
        }
        let mut seen = HashSet::new();
        let paths: Vec<String> = playlist.track_indices.iter().filter_map(|&at| listings.get(at)?.as_ref())
            .map(|l| l.track.path.clone()).filter(|path| seen.insert(path.clone())).collect();
        let key = crate_key(db_id, playlist);
        if receipt.crates.get(&key).is_none_or(|written| written.asked != asked) {
            // Claimed before it is written, or after a stop it would look like
            // someone else's.
            let file = free_crate(&crates, &asked, receipt);
            receipt.crates.insert(key.clone(), CrateWritten { file, asked, tracks: Vec::new() });
            receipt.save(root).map_err(|e| stick_error(&e))?;
        }
        let Some(ours) = receipt.crates.get_mut(&key) else { continue };
        let at = crates.join(&ours.file);
        let old = match std::fs::read(&at) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(stick_error(&error)),
        };
        let new = match &old {
            Some(bytes) => write::update_crate(bytes, &ours.tracks, &paths).map_err(|e| library_error(&e))?,
            None => write::new_crate(&paths),
        };
        if old.as_ref() != Some(&new) { write_file(&at, &new)?; changed = true; }
        ours.tracks = paths;
        report.playlists += 1;
        if old.is_none() { report.playlists_added += 1; }
        written.push((at, new));
    }
    receipt.save(root).map_err(|e| stick_error(&e))?;
    report.tracks = count(all.len());
    report.verified = reads_back(root, &all, &written);
    report.up_to_date = report.verified && !changed && report.tracks_added + report.tracks_updated == 0 && report.skipped.is_empty() && report.failed.is_empty();
    Ok(())
}

/// The names of a playlist's folders, then its own.
fn levels(playlists: &[SourcePlaylist], playlist: &SourcePlaylist) -> Vec<String> {
    let mut levels = vec![playlist.name.clone()];
    let mut above = playlist.parent_id;
    // Bounded, in case a damaged tree goes in a circle.
    for _ in 0..16 {
        let Some(parent) = playlists.iter().find(|p| p.folder && p.id != 0 && p.id == above) else { break };
        levels.insert(0, parent.name.clone());
        above = parent.parent_id;
    }
    levels
}

/// `asked`, numbered when a crate of that name is there, whoever made it, or
/// is another playlist's.
fn free_crate(crates: &Path, asked: &str, receipt: &Receipt) -> String {
    let taken: HashSet<String> = receipt.crates.values().map(|written| folded(&written.file)).collect();
    let stem = asked.strip_suffix(".crate").unwrap_or(asked);
    let mut n = 1;
    let mut file = asked.to_owned();
    while taken.contains(&folded(&file)) || crates.join(&file).symlink_metadata().is_ok() {
        n += 1;
        file = format!("{stem} ({n}).crate");
    }
    file
}

/// Whether the library reads as any other would, lists every track, and holds
/// what was written, with the tracks' files there.
fn reads_back(root: &Path, listings: &[Listing], written: &[(PathBuf, Vec<u8>)]) -> bool {
    let Ok(Some(found)) = library::read(root) else { return false };
    let known: HashSet<&str> = found.tracks.iter().map(|t| t.path.as_str()).collect();
    listings.iter().all(|l| known.contains(l.track.path.as_str()) && root.join(&l.track.path).is_file())
        && written.iter().all(|(at, bytes)| std::fs::read(at).is_ok_and(|now| now == *bytes))
}

#[cfg(test)]
#[path = "serato_export_tests.rs"]
mod tests;
