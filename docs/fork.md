# Fork

This repository is a **tracking fork** of [chrisle/rbxport](https://github.com/chrisle/rbxport)
that adds a rekordbox-style performance mode: a DJ controller (first the
Pioneer DDJ-FLX4) drives the two decks, with headphone cueing on the
controller's sound card. Upstream explicitly keeps controllers out of scope
(upstream #606, #690), so this lives here and never goes back as a PR.

We take upstream wholesale, one sync per PR, through claude-kit's `fork-sync`
skill. Syncs are **merges, never rebases**: a merge keeps upstream's SHA as an
ancestor so the next sync finds its own base, and it never rewrites our
history. "Stay rebaseable on upstream" is achieved by keeping our diff
additive, not by rebasing.

Fork marker: `FLX:`. Every edit to an upstream file carries it in a comment on
the changed lines (`git grep -n 'FLX:'` lists every divergence). New files
need no marker; their paths are listed below.

## Where our code lives (additive, never conflicts)

| Path | What |
| --- | --- |
| `crates/rbl-controller/` | Tauri-free controller logic: MIDI bytes ⇄ typed events, LED model, per-controller maps (FLX4 first). |
| `crates/rbl-serato/` | Reads and writes a Serato library and the tags in its files. Tauri-free. |
| `src-tauri/src/device_library/serato.rs`, `src-tauri/src/device_library/serato_receipt.rs`, `src-tauri/src/device_library/serato_tests.rs` | Serato in the Devices tree: rows, cues, grid, an in-memory waveform, and import. |
| `src-tauri/src/device_library/serato_export.rs`, `src-tauri/src/device_library/serato_export_tests.rs` | Export Playlist and Export Track for Serato: tagged copies, crates and the library on the stick. |
| `src-tauri/src/perform/` | The app side: device discovery and hot-plug, the MIDI thread, the fast path into `rbl-deck`, the slow path (events to the UI), LED feedback. |
| `src/perform/` | The UI side: the bridge that turns controller events into `runCommand` calls and reports deck state back for LEDs. |
| `e2e/perform-mode.spec.ts` | LIBRARY / PERFORM in a real browser. |
| `e2e/serato-stick.spec.ts`, `e2e/serato-export.spec.ts` | A Serato stick browsed and loaded, and the Serato export menu, in a real browser. |
| `src/ipc/perform.ts` | The bridge's IPC, kept out of upstream's `Backend`. |
| `crates/rbl-deck/src/cue.rs`, `crates/rbl-deck/tests/cue.rs` | The headphone bus and its tests. |
| `crates/rbl-deck/src/mixer/filter.rs` | The FILTER knob's low-pass and high-pass. |
| `crates/rbl-anlz/src/cue_edit.rs`, `crates/rbl-onelibrary/src/cues.rs`, `crates/rbl-export/src/device_library/cue_write.rs`, `src-tauri/src/grid/stick_cues.rs` | Cue edits on a USB track, from the bytes up to the command (`docs/perform/stick-cues.md`). |
| `src-tauri/src/fork.rs` | What the fork turns off in upstream's app: the update check. |
| `docs/perform/` | Design notes and the controller references. |
| `scripts/fork/` | `upstream.mjs`: `status` before a sync, `check` on every test run. |
| `AGENTS.md`, `CLAUDE.md`, `docs/fork.md`, `docs/decisions.md` | Fork context. Upstream has none of these. |

## Divergences in upstream files

Each one is a conflict point at the next sync, so each must be small and
marked. Add to this list in the same change as the edit.

- `src-tauri/src/lib.rs` (5, one of them under cue edits below): `mod perform;` and `mod fork;` after
  `mod network_labels;`;
  `crate::perform::start(app.handle())` in `setup` after
  `spawn_library_load` (it manages `Arc<Perform>` itself and starts the
  controller watcher); `perform_status, perform_leds, perform_resync` at the end of
  `generate_handler!`.
- `src-tauri/Cargo.toml` (1): the `rbl-controller` path dependency after
  `rbl-deck` (`midir` was already there per platform).
- The channel fader: `crates/rbl-deck/src/mixer.rs` (5) gives
  `ChannelSettings` a `level` (default 1.0) with `set_level`/`level`, and
  `Channel::process` multiplies it into the crossfader gain before
  smoothing, so it sits after the PFL tap. Tested in our `tests/cue.rs`.
- The FILTER knob: `crates/rbl-deck/src/mixer.rs` (9) declares `mod filter`,
  gives `ChannelSettings` a `filter` (default centre) with
  `set_filter`/`filter`, and runs it in `Channel::process` between the EQ sum
  and the PFL tap. The filter is ours, in `crates/rbl-deck/src/mixer/filter.rs`.
- No self-update: `src-tauri/src/update.rs` (1), `ask_feed` calls
  `fork::refuse_update_check` before it contacts a feed. A test in `fork.rs`
  fails if a sync loses the line or adds another place that asks a feed.
  `src/views/settings/AboutPane.tsx` (2): an import, and our sentence in place
  of the one about background updates.
- `src/app/App.tsx`, the controller: four `FLX:` lines: the `usePublishPerformSync` import
  after the `useNativeMenu` import; the lazy `PerformBridge` import after the
  other `lazy(...)` dialogs; `usePublishPerformSync(sync.on)` right after the
  `sync` state (`on` is the button's light; not `isFollowing`, which is false
  on the master); `<Suspense fallback={null}><PerformBridge /></Suspense>`
  right after `<ConfirmHost />` in the render.
- `src/app/App.tsx`, LIBRARY / PERFORM (the logic is `src/perform/performMode.ts`):
  `usePerformMode(...)` and `stage` right after the `layout` state;
  `changeLayout` asks `chooseLayout` first, and is a `useEventCallback` so it
  reads the current mode; `togglePerformMode` in `SHELL_COMMANDS`; the
  `performing` prop and the decks' extra class. `deckCount(stage)` replaces
  `deckCount(layout)` wherever the question is which decks are *mounted*
  (Traffic Light, `twoDecks`, continuous play, scripts, the lists' `players`,
  the decks, mixer strip, deck B, deck A's sync props). What is *drawn* (the
  transport rail, `data-mixer`, zoom and jump) still reads `layout`. A new
  upstream `deckCount(layout)` has to be sorted into one or the other.
- `src/views/topbar/TopBar.tsx` (5): the `ModeSwitch` import, its
  `performing` prop, and the switch after `LayoutMenu`.
- `src/views/player/MixerStrip.tsx` (5): `performResync()` after each of the
  strip's three resets (channels, crossfader on mount, crossfader on
  unmount), so a connected controller keeps its knobs and faders.
- `src/lib/shortcuts.ts`: three `FLX:` lines: `"togglePerformMode"` in the
  `Action` union and its binding (command + E) before `menu.import`, and
  `"cueRelease"` after `"cue"`. No key binds `cueRelease`. (`loadPlayer2` is
  upstream's since v1.10.0.)
- `src/views/player/Player.tsx`: four `FLX:` lines: the `usePublishPerformDeck`,
  `usePublishPerformLoop` import after the CSS module import; `usePublishPerformDeck(deck, { cues, padMode })`
  right after `useTrackCues`; `usePublishPerformLoop(deck, …)` right after the
  `loopIn` state (it needs that and `playback.loop`); in `deckCommands`, `cueRelease` (calls
  `dropCue`, what the cue key's keyup calls) after `cue`.
- Cue edits on a USB track (`docs/perform/stick-cues.md`):
  - one module line each: `crates/rbl-anlz/src/lib.rs` (`cue_edit`),
    `crates/rbl-onelibrary/src/lib.rs` (`cues`),
    `crates/rbl-export/src/device_library.rs` (`cue_write`) and
    `src-tauri/src/grid.rs` (`stick_cues`). The last two are child modules so
    they can use the grid write's private helpers. `write_cues` repeats
    `write_grid`'s checks: a sync that changes those must change it too.
  - `src-tauri/src/lib.rs`: `stick_cue_edit` in `generate_handler!`.
  - `src/views/player/useCueWriter.ts`: `cueWriteReason` and `useCueWriter`
    take the track's `deviceSource`; with one, edits go to `stickCueEdits`
    and queue instead of being dropped.
  - `src/views/player/useHotCues.ts`, `src/views/player/useMemoryCues.ts`: a
    `deviceSource` field passed to both. `src/views/player/Player.tsx`: three
    lines that supply it.
  - `src/views/player/useTrackCues.ts`: `identifyStickCues` around the fetch.
- `scripts/check-bundle-size.ts` (1): 5 KB added to upstream's total-bundle
  limit for performance mode (2.2 KB today). `perf-budgets.json` stays theirs.
- Serato sticks (`docs/perform/serato-format.md`), under the format name
  `serato`, which upstream's `format_from` refuses, so every stick edit does:
  - `src-tauri/src/device_library.rs` (8): `mod serato`; `device_libraries`
    adds the Serato library; `open_view`, `device_track_cues`, `read_plan`,
    `prepare_stick_analysis` and `device_analysis_proofs` branch on the format
    first, and each Serato track is saved at once. A new upstream reader needs
    the same branch.
  - `src-tauri/src/device_import_retry.rs` (3): a Serato import's receipt
    leaves out the analysis files, which we make, and goes by the audio.
  - `src-tauri/src/analysis.rs` (2): `rekordbox_waves` is `pub(crate)`; an
    analysis first finishes an interrupted Serato import.
  - `src-tauri/src/commands.rs` (5): `track_beats` branches on the format, and
    `deck_load` calls `serato::loaded` for the metronome grid and waveform.
  - `src-tauri/Cargo.toml` (1): the `rbl-serato` dependency.
  - Export: `src-tauri/src/commands.rs` (1), `mod serato_export`, a child module
    so it can use the private export reservation and selection;
    `src-tauri/src/lib.rs` (2), its commands; `crates/rbl-db/src/lib.rs` (1),
    `process_running` is `pub`; `src/app/App.tsx` (18), each stick listed in the
    export menus for rekordbox, for Serato and for both, and `writeToDevice` and
    `exportTrackTo` run `exportSteps` around upstream's call. The body of the
    loop in `exportTrackTo` keeps upstream's indentation, so it still merges.
    `src/app/App.exportPlaylist.test.tsx`, `e2e/context-menu.spec.ts`,
    `e2e/export-menu-error-retention.spec.ts` and
    `e2e/playlist-migration.spec.ts` (4 lines in all) expect the names with a format.
  - `src/ipc/types.ts` (1) and `src/lib/deviceLibrary.ts` (6): the format, its
    node ids and name, and its place directly under the stick.
- `e2e/cue-control-routing.spec.ts`: upstream expects a USB track's cues to be
  read-only. Ours are editable, so two tests expect the pads and menus enabled;
  the check that nothing is written to the collection stays.
- `crates/README.md`: a `## Performance (fork)` table listing
  `rbl-controller` and `rbl-serato`, marked `FLX:` on its heading.
- The cue (headphone) bus, a second stereo pair on output lanes 3–4, opt-in
  through `StreamWish::cue`; the logic is ours in `crates/rbl-deck/src/cue.rs`
  and `tests/cue.rs`. `FLX:` lines per file:
  - `crates/rbl-deck/src/sink.rs` (14): `Render` takes `Option<&mut [f32]>`
    (the cue pair); `StreamWish` gains `cue: bool`; `configure()` calls
    `cue::widen_for_cue` (widens only when `wish.cue`); `Taps` carries the
    flag into `build()`, which calls `cue::write_cue_lanes` after upstream's
    `write_output_channels`; `NullSink` passes `None`. A new upstream test
    that builds a `Render` closure needs a second `_` argument: it fails to
    compile without a textual conflict.
  - `crates/rbl-deck/src/mixer.rs` (9 of its 23; the others are the
    channel fader and FILTER above): `Channel::process` gains a pre-fader `tap`, the
    cue pair plus the deck's PFL flag; post-EQ samples are added into it at
    a per-frame smoothed gain (`Channel::pfl`), so PFL ramps, not clicks.
  - `crates/rbl-deck/src/lib.rs` (19): `mod cue`, `CueSettings` export,
    `Engine::cue()`, and the PFL taps (each deck's flag passed to its strip)
    plus `CueMixer::finish` (with the
    master's `LimiterSettings`) in the render closure.
  - `src-tauri/src/commands.rs` (1): `set_audio_config` builds its wish with
    `..player.wish()`, so a Preferences change keeps the perform host's `cue`.
  - `crates/rbl-deck/tests/allocations.rs` (6): the measured sink passes a
    cue pair, with deck A PFL'd, so the cue path stays allocation-free.
  - `crates/rbl-deck/examples/stripcost.rs` (1): `None` for the new `tap`;
    `crates/rbl-deck/examples/startcost.rs` (1) and `src-tauri/examples/deck_smoke.rs` (1):
    the two-argument `Render` closure.

`node scripts/fork/upstream.mjs check` enforces this list: every line we add
to an upstream file carries the marker, no upstream code is only deleted, and
every file we touch or add is named above. `pnpm test` runs it. A sync must
update the Sync record's commit, or the check fails.

Rules for an upstream-file edit:

1. Prefer a new file plus a one-line hook over a change in place.
2. No reformatting, no renames, no moving code in upstream files.
3. If upstream's `Player.tsx` or `commands.rs` needs a behaviour we lack,
   add it as a new command/handler registered from our files, not by
   editing their bodies.

## Syncing

1. `node scripts/fork/upstream.mjs status`: the newest upstream release, how
   far ahead it is, and which files would conflict. Changes nothing but tags.
2. `/fork-sync`: the merge, on its own branch and PR.

Sync at every upstream release. v1.9 to v1.14.1 in one go was 1,116 commits.

## Sync record

| upstream | type | synced | upstream commit |
| --- | --- | --- | --- |
| https://github.com/chrisle/rbxport.git (`main`) | tracking | v1.15.0 (main 2026-12-30) | 33a1f55ee81284eb0eb0e5060b4ea3504c69df24 |

- 2026-11-02: forked at upstream `main` b739d369 ("test: cover the fixed beat
  jumps' seek end to end", 2026-10-18). Upstream's `dev` branch is its
  integration branch and is ahead of `main`; we track `main` (released
  state) and sync when upstream cuts a release.
- 2026-12-28: merged v1.14.1, b739d369..54a81211 (1,116 commits, v1.10.0 to
  v1.14.1), whole, nothing skipped. Five conflicts:
  - `Player.tsx`, `shortcuts.ts`: upstream now ships `loadPlayer2`; ours dropped.
  - `App.tsx`: `synced` became `SyncState`; the LED hook reads `sync.on`.
    The other two were neighbouring imports.
  - `sink.rs`: upstream split out `Taps` and `write_output_channels`; the cue
    bus now hangs off both, so the four `build` calls are upstream's again.
  - `rbl-deck/src/lib.rs`: a neighbouring import.
- 2026-12-31: merged v1.15.0, 54a81211..33a1f55e (15 commits), whole, nothing
  skipped, no conflicts.

## Known gaps against upstream

- The channel fader and FILTER have no control on screen. Unplug the
  controller with one off its rest position and the deck stays that way until
  it is plugged back in or the audio engine restarts. Resetting them instead
  would bring a faded-out deck back at full level when a cable drops.
- About > "Check for updates" ends in upstream's generic "Couldn't check for
  updates. Please try again.", though the check is off on purpose.
- Upstream (v1.12+) hands MASTER to the other deck when the crossfader or a
  trim takes the master off air, as reported by the on-screen `MixerStrip`.
  The controller's crossfader and trims go straight to the engine, so the UI
  does not see them and that handoff does not happen from the hardware.

## Notes

- Upstream's `.gitignore` ignores `AGENTS.md` and `CLAUDE.md`. Ours were
  added with `git add -f` once; a tracked file stays tracked regardless of
  ignore rules, so `.gitignore` itself is not edited.
