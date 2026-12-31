# Decisions

Dated, newest last. Why / Decision / Consequence, kept short. Standing rules
live in `AGENTS.md`; the fork's upstream relationship in `docs/fork.md`.

## 2026-11-02 — Fork rbxport rather than build a DJ app or extend Mixxx

Why: rbxport already has the three expensive parts (own BPM/grid/key/waveform
analysis in `rbl-analysis`, a lock-free two-deck engine with key lock and a
mixer strip in `rbl-deck`, a rekordbox-faithful 2-player UI). Upstream rules
controllers out of scope (#606, #690), so it will never ship this.
Decision: tracking fork, additive code, `FLX:`-marked hooks, merge syncs.
Consequence: we live with upstream's lints and a 3,000-line `Player.tsx` we
must not edit; anything it lacks is added as a new registered command.

## 2026-11-02 — Track upstream `main`, not `dev`

Why: upstream's CI merges every PR into `dev` continuously; `main` moves at
releases. Syncing `dev` would mean merging unreleased, partly validated work.
Decision: `docs/fork.md` records `main`; sync at upstream release tags.
Consequence: we are at most one release behind; a needed `dev` fix is
cherry-picked with `-x` and noted in `docs/fork.md`.

## 2026-11-02 — Controller input splits into a fast path and a slow path

Why: hot cues, beat jump, quantize and sync are frontend logic in upstream
(`useHotCues`, `deckQuantize.ts`, `sync.ts`), reachable through
`runCommand`. Duplicating them in Rust would fork their behaviour and conflict
with every upstream change to them. But jog, faders and EQ at MIDI rate cannot
afford a Rust → webview → Rust round trip per message.
Decision: `src-tauri/src/perform` sends engine-native controls (jog/scrub,
play/pause, tempo, faders, EQ, trim, crossfader) straight to `rbl_deck::Engine`;
everything else is emitted as `perform:event` and `src/perform` runs the
matching `runCommand(action, {scope})`.
Consequence: two code paths to keep consistent; the bridge must report UI-owned
state (cue slots, loop, sync) back to Rust for LED feedback.

## 2026-11-02 — Controller logic is a Tauri-free crate

Why: upstream's architecture keeps every protocol and format in an `rbl-*`
crate with byte-level tests, and `midir` device I/O is OS-gated.
Decision: `crates/rbl-controller` holds the FLX4 map (bytes ⇄ typed events,
LED model) as pure functions with tests; `src-tauri/src/perform` owns the
device. The map is derived from Mixxx's GPL-2 FLX4 mapping (same licence as
rbxport) and recorded in `docs/perform/flx4-midi.md`.
Consequence: a second controller is a new map module and a test file, no app
changes.

## 2026-11-02 — FLX4 LEDs render as a fixed frame and diff

Why: pad LEDs are addressed by the shown mode's notes, so a mode change must
clear the old mode's pads; ad-hoc per-field diffing misses those clears.
Decision: `Leds` renders every driven address in a fixed order (pads lit only
for `pad_mode`), and `messages(previous)` diffs two frames elementwise.
Consequence: diffing re-sends the jog-ring "loaded" animation only when
`loaded` changes; to retrigger it on a second load the host clears `loaded`
for one frame. Shutdown writes the all-off frame plus the sampler pads.

## 2026-11-02 — Bridge IPC lives in `src/ipc/perform.ts`; UI LED state via a store

Why: adding `perform_*` to upstream's `Backend` means editing its types, client
and mock. Hot cue slots, pad mode (Player) and SYNC (`App.tsx`) are component
state; CUE's preview ends on the key's keyup, not a command.
Decision: a standalone IPC module, no-op outside Tauri. `src/perform/deckState.ts`
is a tiny store Player and App publish to from one-call `FLX:` hook lines;
master tempo/CUE come from `deck:tick`, Q from `deckQuantize.ts` per tick. Ours:
`cueRelease` and `loadPlayer2` actions. Unnamed shift variants run nothing.
Consequence: Player's pad row is only "cue" or "grid", so `padMode` is never
beatJump/beatLoop/keyShift from the UI; the host owns those pages.

## 2026-11-02 — The cue bus taps the strip, and lives behind `Option`

Why: PFL must be post-EQ, pre-fader; running the EQ a second time per deck
doubles the strip's cost, and a separate cue renderer would fork the mixer.
Decision: `Channel::process` adds its post-EQ sample into an optional `tap`
(the sink's cue chunk directly, no extra engine buffers); `Render` takes
`Option<&mut [f32]>`, `None` below four lanes, so a stereo device computes
nothing cue-related. The cue mix reads the post-limiter, post-clamp master.
Consequence: `CueMixer` owns a second `Limiter` on the PFL sum, driven by the
master's `LimiterSettings` (one switch for both; off, the cue only clamps).
It runs before the master is blended in, not after the mix as first asked:
limiting the blend delays the master twice and combs a deck that is both cued
and live.

## 2026-11-02 — Widening to four output lanes is opt-in (`StreamWish::cue`)

Why: a four-out audio interface's lanes 3–4 are not necessarily headphones;
widening every device would send the cue mix to someone's monitors or a
second zone. Only a connected controller says where the headphones are.
Decision: `StreamWish` gains `cue: bool`, default false. False keeps the
device's default lanes and hands the render `None`, as upstream; true widens
to the fewest lanes ≥4 at the same format and rate. `set_audio_config` keeps
`cue` via `..player.wish()`. The perform host sets it on controller connect.
Consequence: setting it drops the engine (`Player::set_wish` returns true), so
the host emits `deck:reset` as `set_audio_config` does.

## 2026-11-02 — The perform host owns pad mode, tempo range and engine replay

Why: the FLX4 switches pad pages itself and the UI never reports them; the UI's
tempo range is frontend-only; a cue-bus `set_wish` rebuilds the engine at defaults.
Decision: `HostState` tracks the page from mode-button presses (LEDs prefer it);
the slider is a fixed ±6 % (`TEMPO_RANGE`) with soft takeover (inactive after a
connect or rebuild until within 0.001 of, or across, the deck's tempo); mixer
values and PFL, never tempo, are replayed onto any engine not seen (by `Weak`).
Consequence: SHIFT+SYNC's range never reaches the slider; masterTempo/quantize left the LED wire.

## 2026-11-02 — The cue bus follows the audio output, not the MIDI link

Why: lanes 3–4 are headphones only on the FLX4's own sound card; a controller
plugged in while playing through speakers must not widen them, and a dropped
MIDI send must not rebuild a playing engine.
Decision: `perform-out` sets `cue` to "the output the Player opens is named
DDJ-FLX4", checked on connect, on engine rebuild and on a `Player::device` change,
calling `set_wish` only on a difference. Disconnect leaves the wish alone.
Consequence: a system-default switch with no rebuild is seen at the next rebuild.

## 2026-12-28 — Performance mode has its own bundle allowance

Why: upstream v1.14.1 alone is 339.6 KB gz of its 340 KB total limit, so any
add-on fails the gate however small; ours is 2.2 KB.
Decision: `check-bundle-size.ts` adds 5 KB to upstream's limit on one `FLX:`
line; `perf-budgets.json` is not edited. The initial-chunk gate is unchanged.
Consequence: upstream's future limit changes apply to us as they are.

## 2026-12-28 — A test holds performance mode to being an add-on

Why: "additive, `FLX:`-marked, listed in `docs/fork.md`" was prose, and three
files had already gone unlisted. Each unlisted edit is a surprise at a sync.
Decision: `scripts/fork/upstream.mjs check` diffs the tree against the synced
upstream commit; `src/perform/fork.test.ts` runs it in `pnpm test`.
Consequence: the test needs git history (not a shallow clone), and a sync
branch fails it until `docs/fork.md` records the new commit.

## 2026-12-28 — The fork never checks for updates

Why: upstream's feed offers upstream's builds, signed with the key this app
trusts; an installed copy of the fork would silently become the official app.
Decision (owner): `update::ask_feed` refuses before any network call, on both
channels. Upstream's settings stay on screen with a sentence saying they do
nothing, rather than being cut out of its `AboutPane`.
Consequence: a new version means a sync and a build. A feed of our own would
need our own signing key and `SELF_UPDATE` back on.

## 2026-12-28 — CALL and RELOOP choose by the loop, in the bridge

Why: BiteDJ's CALL and RELOOP do more with the same buttons, but which command
to run depends on the deck's loop, and `commandsFor` knew no deck state.
Decision: Player publishes `playback.loop`, the value upstream's `reloop` and
`loopHalf` test themselves, and the table has a row per loop state. The owner
gave up SHIFT + CALL's 8 bar jump for storing and deleting memory cues.
Consequence: a button and its command never disagree about the loop. Beat FX
waits until the owner has played on the hardware.

## 2026-12-28 — The TEMPO slider's range is the host's, in the screen's steps

Why: the screen's range is `useState` inside `TempoSlider` and `TempoField`,
one each, so sharing it means editing both upstream components.
Decision: `TempoRange` per deck in `route.rs`, with upstream's four steps, not
Mixxx's (6/10/16/25 %) or BiteDJ's. A change re-arms soft takeover.
Consequence: the screen does not show the controller's range; the log does.

## 2026-12-28 — FILTER is two always-running filters behind one knob

Why: a filter that starts cold, or turns from low-pass to high-pass, begins
from the wrong state and thumps when the knob is thrown.
Decision: `mixer/filter.rs` runs a low-pass and a high-pass on every frame and
the knob fades one in; at centre the input is returned to the bit. A child
module of `mixer`, so it shares upstream's private `flush`.
Consequence: a small cost while the knob is at rest (`examples/stripcost.rs`).
Corners, resonance and detent are [ASSUME], to be tuned by ear.

## 2026-12-28 — Stay on Tauri; egui only as a second window, if ever

Why: the owner asked about egui, which ArtCraft uses for a second app beside
its Tauri one. Swapping would rewrite the whole React UI, hot cue, beat jump,
quantize and sync logic included, and end upstream's UI syncs. Jog, faders,
EQ and FILTER already bypass the webview, so little would feel faster.
Decision: keep Tauri. If the webview ever holds playing back, first move the
button logic into Rust, then add a native performance window on `rbl-deck`.
Consequence: pads, PLAY and loop buttons keep a webview hop.

## 2026-12-28 — LIBRARY parks the decks instead of unmounting them

Why: upstream's smaller layouts unmount deck B and the mixer strip, which
pauses the deck, flattens trims, EQ and crossfader, and leaves the
controller's buttons unanswered. That is no way to look something up mid-set.
Decision: `performMode.ts` owns the mode. After PERFORM, LIBRARY draws its own
layout while `stage` keeps both decks and the mixer mounted, hidden by CSS. A
layout picked in PERFORM parks too; leaving a visible 2 PLAYER in LIBRARY
still pauses, as upstream.
Consequence: every `deckCount` in App.tsx asks about `stage` or `layout`.

## 2026-12-28 — The hardware mixer outlives the mixer strip

Why: the strip sets the engine to flat when it mounts, so pressing PERFORM
with the FLX4 connected left the engine disagreeing with its knobs.
Decision: each strip reset is followed, once it has landed, by
`perform_resync`, which replays the controller's positions.
Consequence: the on-screen strip still draws flat; it never showed hardware.

## 2026-12-28 — Serato tags go on USB copies only

Why (owner): Serato keeps cues and grids inside the audio files, and the
collection's own files must never be modified by an export.
Decision: a future Serato export tags the stick's copies, as a step of the
export (like CDJ conversion), not a pass after it, which the next sync would
undo. Serato export waits for a test stick opened in real Serato.
Consequence: Serato does not see those cues on the computer's own files.

## 2026-12-28 — Cue edits on a stick change bytes, not decoded lists

Why: a stick has a cue in up to three lists and a database row, written by
rekordbox or a player, with fields nobody here has decoded.
Decision: `rbl_anlz::cue_edit` keeps every entry it was not asked to change
byte for byte and encodes only the new one; a track with no OneLibrary rows is
left without; the write reuses the grid edit's lease, backup and journal.
Consequence: no undo (the backups are the way back), and `write_cues` repeats
`write_grid`'s checks because upstream's function cannot be split in place.
A sync that changes `write_grid`'s checks must change `cue_write.rs` too.

## 2026-12-28 — The fork may raise its bundle allowance

Why: the limit guards upstream's start-up time, and performance features are
ours to pay for. The owner said to raise it when a feature needs it.
Decision: raise the `FLX:` line in `scripts/check-bundle-size.ts`, never
`perf-budgets.json`, and update `docs/fork.md` in the same change.
Consequence: the 150 KB initial-chunk gate stays; new UI is still lazy-loaded.

## 2026-12-28 — Order for Serato, and what is known so far

Why: the research was done in a conversation and would be lost.
Decision: browse, play and import a Serato USB first; export after a small
stick has been tried in real Serato. Findings are in `docs/perform/serato.md`.
Consequence: the Serato version the owner uses is needed before export.

## 2026-12-28 — A Serato stick is a read-only format in the device view

Why: Serato is neither of upstream's two stick formats, and every rekordbox
edit path must stay away from it.
Decision: rows use upstream's device view under the format name `serato`, which
`format_from` refuses, so edits fail closed. We read `database V2` and crates,
not 4.x's SQLite. Import is a separate change that must bring cues and grid:
an imported track is matched, not updated, by a later import.
Consequence: a new upstream command that reads a stick needs a `serato` branch;
one that writes needs nothing. Waveforms live in memory, only while loaded.

## 2026-12-28 — A Serato import goes through upstream's import, analysis made here

Why: a later import matches a track and does not update it, so cues and grid
have to come the first time, also after a quit halfway.
Decision: `serato::read_plan` gives a crate to upstream's `plan_import`;
`serato::prepare_analysis` authors the DAT, EXT and 2EX files from the copy.
The retry receipt goes by the audio digest, which covers the tags; our files may
differ in the next version, and Serato's numbering moves. An analysis of a track
with a receipt finishes the import first, or our grid would end its claim.
Consequence: waveforms are written too; a later analysis would replace the grid.

## 2026-12-28 — A Serato export makes its own copies, beside the rekordbox ones

Why: `rbl-export` rests on "the copy equals the source"; tagging inside it would
risk the rekordbox side and every upstream sync.
Decision: replaces "as a step of the export" above. `serato_export.rs` writes
tagged copies to `Serato Music/`, keeps Serato's records as they are, never
deletes, and never replaces a copy changed on the stick since. Built before a
stick was tried in real Serato, because the owner asked for it next.
Consequence: a stick for both apps holds the music twice. Try one in Serato
before relying on it at a gig.

## 2026-12-31 — An export names its format, and both is a separate choice

Why (owner): a menu entry that only says "Lexar" does not say what it writes,
and Export Track had no Serato choice at all.
Decision: every export menu offers rekordbox, Serato, or both. One format is
the normal case; both asks first, because it stores the music twice. Sharing
one copy is not possible: Serato's cues live in the file, and a rekordbox stick
relies on its files matching what its library recorded.
Consequence: upstream tests that pick a stick by its bare name need the format.

## 2026-12-31 — Exported Serato grids are locked, and a copy is updated tag by tag

Why: on the first real try 4.0.7 analysed the copies by itself, replaced 13 of
20 grids, and so changed the files, which made the export treat them as edited.
Decision: write the grid locked. Compare cues and grid with what was written,
not the file, and update a copy Serato has touched in place.
Consequence: adjusting a grid in Serato takes unlocking it first. Such a copy
does not get other changes to the source file. Receipts from version 1 have no
marks: an unlocked grid that differs there is taken for Serato's analysis, and
a cue moved or removed in the collection since looks like the user's own cues,
which stay. A new master put in place of the source does not replace the audio
of a copy Serato has touched.
