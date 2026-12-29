//! A Serato library on a stick, in the Devices tree: browsed and played, never
//! written. Its rows go through the same device view as a rekordbox library's,
//! under a format name [`super::format_from`] refuses, so every command that
//! edits a stick refuses a Serato one without a check of its own.
//!
//! Formats: `docs/perform/serato-format.md`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rbl_index::device::{DeviceRow, DeviceView};
use rbl_serato::library::{self, Library, Track};
use tauri::State;

use super::{connected, id_from, plainly_under, DeviceLibraryDto, DeviceNodeDto};
use crate::commands::blocking;
use crate::dto::{CueDto, ViewHandleDto, ViewSpecDto};
use crate::error::{AppError, AppResult, ErrorKind};
use crate::player::Player;
use crate::state::{sort_from_wire, AppState};

/// The library's name on the wire, beside `deviceLibrary` and `oneLibrary`.
pub(crate) const FORMAT: &str = "serato";

/// How often a waveform being drawn is shown, as an analysis does.
const DRAWING_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// The Serato tracks whose waveform is drawn or being drawn. Each is kept only
/// while a deck has it: nothing is saved to the stick.
static DRAWN: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());

fn unreadable(error: &rbl_serato::Error) -> AppError {
    AppError::new(ErrorKind::Internal, "The Serato library could not be read.").with_detail(error.to_string())
}

/// Import has to bring the cues and the grid: a track imported without them is
/// matched, not updated, by a later import.
pub(super) fn import_refusal() -> AppError {
    AppError::new(ErrorKind::Malformed, "Importing from a Serato library is not available yet.")
}

/// `found` with the stick's Serato library after it. A Serato library that
/// cannot be read hides only itself, unless the stick has nothing else.
pub(super) fn with_library(mount: &Path, found: AppResult<Vec<DeviceLibraryDto>>) -> AppResult<Vec<DeviceLibraryDto>> {
    match library::read(mount) {
        Ok(None) => found,
        Ok(Some(serato)) => {
            tracing::info!(device = %mount.display(), tracks = serato.tracks.len(), crates = serato.crates.len(), damaged = serato.damaged, "read a Serato library");
            let mut libraries = found.unwrap_or_else(|error| {
                tracing::warn!(device = %mount.display(), %error, "the rekordbox libraries beside a Serato one cannot be read");
                Vec::new()
            });
            libraries.push(library_dto(&serato));
            Ok(libraries)
        }
        Err(error) => {
            tracing::warn!(device = %mount.display(), %error, "the Serato library cannot be read");
            match found {
                Ok(libraries) if libraries.is_empty() => Err(unreadable(&error)),
                found => found,
            }
        }
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn library_dto(library: &Library) -> DeviceLibraryDto {
    let mut depths: HashMap<u32, u32> = HashMap::new();
    let nodes = library.crates.iter().map(|c| {
        let depth = depths.get(&c.parent).map_or(0, |above| above + 1);
        depths.insert(c.id, depth);
        let inside = library.crates.iter().filter(|other| other.parent == c.id).count();
        // Serato has no folders. A crate that only holds others is shown as
        // one; a crate with tracks of its own stays a list that opens them.
        let folder = c.tracks.is_empty() && inside > 0;
        DeviceNodeDto {
            id: c.id.to_string(),
            parent_id: c.parent.to_string(),
            name: c.name.clone(),
            folder,
            depth,
            count: count(if folder { inside } else { c.tracks.len() }),
        }
    }).collect();
    DeviceLibraryDto { format: FORMAT, tracks: count(library.tracks.len()), nodes, logical: false, edit_revision: None }
}

fn row(mount: &Path, id: u32, track: &Track, at: usize) -> DeviceRow {
    DeviceRow {
        id,
        position: count(at + 1),
        path: mount.join(&track.path),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        genre: track.genre.clone(),
        label: track.label.clone(),
        key: track.key.clone(),
        comment: track.comment.clone(),
        date_added: if track.added == 0 { String::new() } else { rbl_core::time::format_utc(i64::from(track.added), 0).chars().take(10).collect() },
        bpm_x100: track.bpm_x100,
        duration_sec: track.duration_sec,
        // The deck asks for a grid and a waveform only for an analysed row;
        // the ones made here on load answer it.
        analysed: true,
        ..DeviceRow::default()
    }
}

/// A crate's rows in its order, or every track for crate 0. A row's id is its
/// place in the database, which only has to hold while the view is open.
fn rows(mount: &Path, library: &Library, crate_id: u32) -> Option<Vec<DeviceRow>> {
    let ids = (1_u32..).zip(&library.tracks);
    if crate_id == 0 {
        return Some(ids.enumerate().map(|(at, (id, track))| row(mount, id, track, at)).collect());
    }
    let by_path: HashMap<&str, (u32, &Track)> = ids.map(|(id, track)| (track.path.as_str(), (id, track))).collect();
    let listed = library.crates.iter().find(|c| c.id == crate_id)?;
    Some(listed.tracks.iter().filter_map(|path| by_path.get(path.as_str())).enumerate().map(|(at, (id, track))| row(mount, *id, track, at)).collect())
}

pub(super) async fn open_view(state: &State<'_, Arc<AppState>>, path: String, playlist: String, spec: &ViewSpecDto) -> AppResult<ViewHandleDto> {
    let handle = Arc::clone(state);
    let parsed = rbl_index::ViewSpec {
        source: rbl_index::TrackSource::Collection,
        sort: sort_from_wire(&spec.sort),
        descending: spec.descending,
        query: spec.query.clone(),
        filter: rbl_index::TrackFilter::default(),
    };
    let field = spec.search_field;
    blocking("open_view", move || {
        let mount = connected(&path)?;
        let crate_id = id_from(&playlist)?;
        let library = library::read(&mount).map_err(|e| unreadable(&e))?.unwrap_or_default();
        let rows = rows(&mount, &library, crate_id)
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "That playlist is no longer on the device."))?;
        let view = DeviceView::open(rows, &parsed, field).with_source(mount, FORMAT.to_owned());
        let (view_id, len, generation) = handle.open_device_view(view);
        Ok(ViewHandleDto { view_id, len, gen: generation, totals: None })
    })
    .await
}

/// The file a row names, when it is a plain file on the stick at `mount`.
fn file_of(mount: &Path, track: &str) -> Option<PathBuf> {
    rbl_index::folder::loose_path(track).filter(|file| plainly_under(mount, file)).map(Path::to_path_buf)
}

/// A file's tags, or none for a file that cannot be read: it still plays.
fn tags_of(file: &Path) -> rbl_serato::tags::Tags {
    rbl_serato::tags::read(file).unwrap_or_else(|error| {
        tracing::warn!(file = %file.display(), %error, "Serato tags cannot be read");
        rbl_serato::tags::Tags::default()
    })
}

pub(super) async fn track_cues(path: String, track: String) -> AppResult<Vec<CueDto>> {
    blocking("device_track_cues", move || {
        let mount = connected(&path)?;
        Ok(file_of(&mount, &track).map(|file| cues_of(&tags_of(&file))).unwrap_or_default())
    })
    .await
}

/// The pad of each cue and loop, 0 to 15 for A to P, in the order given.
///
/// Serato numbers its eight cues and eight saved loops apart, so both may use
/// one number, but the player and the controllers only have pads A to H. A cue
/// keeps its number. A loop takes its own when no cue has it, then the first
/// one free, and is on I to P, listed but on no pad, only when A to H are full.
fn pads(cues: &[&rbl_serato::tags::Cue]) -> Vec<u8> {
    let mut taken = [false; 8];
    let mut pads: Vec<Option<u8>> = cues.iter().map(|cue| {
        let held = &mut taken[usize::from(cue.index)];
        (cue.end_ms.is_none()).then(|| { *held = true; cue.index })
    }).collect();
    for (pad, cue) in pads.iter_mut().zip(cues).filter(|(pad, _)| pad.is_none()) {
        let held = &mut taken[usize::from(cue.index)];
        if !*held { *held = true; *pad = Some(cue.index); }
    }
    pads.into_iter().zip(cues).map(|(pad, cue)| pad.unwrap_or_else(|| {
        match (0_u8..8).find(|&free| !taken[usize::from(free)]) {
            Some(free) => { taken[usize::from(free)] = true; free }
            None => 8 + cue.index,
        }
    })).collect()
}

fn cues_of(tags: &rbl_serato::tags::Tags) -> Vec<CueDto> {
    let cues: Vec<_> = tags.cues.iter().filter(|cue| cue.index < 8).collect();
    cues.iter().zip(pads(&cues)).map(|(cue, pad)| {
        let [r, g, b] = cue.rgb;
        CueDto {
            comment: cue.name.clone(),
            id: String::new(),
            position_ms: cue.start_ms,
            out_ms: cue.end_ms.unwrap_or(0),
            letter: char::from(b'A' + pad).to_string(),
            memory: false,
            active_loop: false,
            colour: Some(format!("#{r:02X}{g:02X}{b:02X}")),
        }
    }).collect()
}

/// A beat as the deck takes it: milliseconds, number in the bar, tempo x100.
type Beat = (u32, u8, u16);

fn beats_of(file: &Path) -> Vec<Beat> {
    tags_of(file).beats().iter().map(|beat| (beat.ms, beat.number, beat.bpm_x100)).collect()
}

pub(crate) async fn beats(path: String, track: String) -> AppResult<Vec<Beat>> {
    blocking("track_beats", move || {
        let mount = connected(&path)?;
        Ok(file_of(&mount, &track).map(|file| beats_of(&file)).unwrap_or_default())
    })
    .await
}

/// After a deck took `track`: for a file of a Serato stick that rekordbox has
/// not analysed, its Serato grid for the metronome, and its waveform drawn in
/// the background. Any other track keeps `grid`.
pub(crate) async fn loaded<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>, state: &Arc<AppState>, player: &Arc<Player>, track: &str, grid: Vec<Beat>,
) -> Vec<Beat> {
    forget_unloaded(state, player);
    if !grid.is_empty() || state.device_assets(track).is_some_and(|assets| assets.analysis_dat().is_some()) { return grid; }
    let id = track.to_owned();
    let found = blocking("deck_load_serato", move || {
        // perf-ok: a few `stat`s up the path of the file a deck just opened.
        let Some(mount) = rbl_index::folder::loose_path(&id).and_then(|file| file.ancestors().skip(1).find(|above| library::is_present(above))) else { return Ok(None) };
        Ok(file_of(mount, &id).map(|file| (beats_of(&file), file)))
    })
    .await;
    let Ok(Some((beats, file))) = found else { return grid };
    draw(app.clone(), Arc::clone(state), Arc::clone(player), track.to_owned(), file);
    beats
}

fn on_a_deck(player: &Player, track: &str) -> bool {
    player.loaded_tracks.lock().values().any(|loaded| loaded == track)
}

fn forget_unloaded(state: &AppState, player: &Player) {
    let loaded: HashSet<String> = player.loaded_tracks.lock().values().cloned().collect();
    DRAWN.lock().retain(|track| {
        let keep = loaded.contains(track);
        if !keep { state.set_drawing(track, None); }
        keep
    });
}

/// Decodes `file` and shows its waveform as it goes, through the slot an
/// analysis draws in. It stays there while a deck has the track.
fn draw<R: tauri::Runtime>(app: tauri::AppHandle<R>, state: Arc<AppState>, player: Arc<Player>, track: String, file: PathBuf) {
    {
        let mut drawn = DRAWN.lock();
        if drawn.contains(&track) { return; }
        drawn.push(track.clone());
    }
    let started = std::time::Instant::now();
    tauri::async_runtime::spawn_blocking(move || {
        // Checked under the lock a load takes, so a track taken off and put
        // back is either still being drawn or drawn again, never neither.
        let show = |waveform: rbl_analysis::waveform::Waveform, event: &str| {
            let mut drawn = DRAWN.lock();
            if !on_a_deck(&player, &track) {
                drawn.retain(|other| *other != track);
                state.set_drawing(&track, None);
                return false;
            }
            state.set_drawing(&track, Some(Arc::new(waveform)));
            drop(drawn);
            let _ = tauri::Emitter::emit(&app, event, &track);
            true
        };
        match waveform(&file, |so_far| show(so_far, "analysis:progress")) {
            Ok(Some(whole)) => {
                show(whole, "analysis:changed");
                tracing::debug!(took_ms = started.elapsed().as_millis(), "drew a Serato track's waveform");
            }
            Ok(None) => {}
            Err(error) => {
                DRAWN.lock().retain(|other| *other != track);
                tracing::warn!(file = %file.display(), %error, "a Serato track's waveform cannot be drawn");
            }
        }
    });
}

/// The file's waveform, with what there is of it offered to `progress` on the
/// way. `None` once `progress` says to stop.
fn waveform(file: &Path, progress: impl Fn(rbl_analysis::waveform::Waveform) -> bool) -> Result<Option<rbl_analysis::waveform::Waveform>, rbl_audio::AudioError> {
    let mut stream = rbl_audio::MonoStream::open(file)?;
    let expected = stream.expected_frames().and_then(|frames| usize::try_from(frames).ok()).unwrap_or(0);
    let mut builder = rbl_analysis::waveform::Builder::new(stream.sample_rate());
    let mut shown = std::time::Instant::now();
    while let Some((chunk, _)) = stream.next_frames() {
        builder.push(chunk);
        if shown.elapsed() >= DRAWING_INTERVAL {
            if !progress(builder.snapshot(expected)) { return Ok(None); }
            shown = std::time::Instant::now();
        }
    }
    Ok(Some(builder.snapshot(builder.samples())))
}

#[cfg(test)]
#[path = "serato_tests.rs"]
mod tests;
