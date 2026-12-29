# Performance mode: design

[Fork](../fork.md) · [Decisions](../decisions.md) · [FLX4 MIDI reference](flx4-midi.md)

Performance mode is upstream's 2 PLAYER layout driven by a controller. Nothing
in the player view changes; the controller is one more way of running the
commands the keys and buttons already run, plus a direct line into the audio
engine for the controls that cannot wait for the webview.

## Pieces

| Piece | Path | Knows about |
| --- | --- | --- |
| Map | `crates/rbl-controller` | MIDI bytes ⇄ `Event`; `Leds` → MIDI bytes. Nothing else. |
| Host | `src-tauri/src/perform/` | `midir` ports, hot-plug, the keep-alive, `rbl_deck::Engine`, Tauri events. |
| Bridge | `src/perform/` | `perform:event` → `runCommand`; UI state → `perform_leds`. |

## Routing: fast path or slow path

The rule: if the engine already has the operation and the control is
continuous or latency-sensitive, the host calls the engine. Otherwise the
host emits `perform:event` and the bridge runs the upstream command.

| Control (FLX4) | Path | Target |
| --- | --- | --- |
| PLAY/PAUSE | slow | `playPause`, which is quantize-aware; see below |
| Platter touch + rotate | fast | `scrub_begin` / `scrub_to_ms` (accumulated) / `scrub_end`: the audible drag is already a scratch primitive |
| Side ring / untouched platter | fast | pitch bend: `set_tempo(base × (1 + k·delta))`, decays to `base` 80 ms after the last tick |
| SHIFT + platter | fast | fast search: `move_ms` by delta × 150 ms |
| TEMPO slider | fast | `set_tempo(ratio)` over the deck's range (`TempoRange`: ±6, ±10, ±16 %, WIDE), stepped by SHIFT + BEAT SYNC. Soft takeover: on connect, after every engine rebuild and on a range change the slider is inactive; it becomes active when its ratio lands within 0.001 of the deck's engine tempo or crosses it between two consecutive slider values. Never replayed onto a rebuilt engine |
| TRIM, EQ ×3, channel fader | fast | `MixerSettings` channel: `set_trim`, `set_band`, fader |
| Crossfader | fast | `MixerSettings::set_crossfade` |
| FILTER | fast | `set_filter`: low-pass to the left, high-pass to the right, off at centre. After the EQ, before the headphone tap |
| HEADPHONES MIX, channel CUE (PFL) | fast | the cue bus (ours, in `rbl-deck`) |
| CUE | slow | `cue` on press, `cueRelease` (ours) on release: ends a preview as the key's keyup does |
| BEAT SYNC / long / SHIFT | slow / slow / host | `sync` / `masterTempo` / next tempo range, on that deck's slider only; the screen's own range is separate view state |
| LOOP IN/OUT | slow | `loopIn`, `loopOut`; the LOOP IN LED blinks while an IN waits for its OUT |
| RELOOP/EXIT | slow | `reloop`; with no loop set, `beatLoop4` |
| CALL ◀ ▶ | slow | loop playing: `loopHalf`, `loopDouble`; otherwise `previousMemoryCue`, `nextMemoryCue`. SHIFT: `deleteMemoryCue`, `memoryCue` |
| Hot cue pads 1–8, SHIFT | slow | `hotCueA`…`hotCueH`, `clearHotCueA`… |
| Beat loop pads | slow | `beatLoop1`…`beatLoop32` on pads 3–8 (upstream's `BEAT_LOOP_BEATS`); the ¼ and ½ pads have no upstream command |
| Beat jump pads | slow | upstream's fixed jumps (`FIXED_JUMPS`) |
| Key shift pads | fast | `set_key_shift(semitones)` |
| BROWSE rotate / press, LOAD 1/2 | slow | `moveDown`/`moveUp` (scope `main`), `loadPlayer1` (scope `a`), `loadPlayer2` (scope `b`); the press has no upstream command |
| Beat FX | — | not built; waits until the owner has played on the hardware |
| Sampler, Pad FX, Keyboard, Smart CFX/Fader | — | not built |

**Play/pause and quantize.** Upstream's `playPause` command waits for the
beat when the deck's Q is on. The host's fast-path play is unquantized. To
keep one behaviour, PLAY goes through the **slow** path (`playPause`): a
button press tolerates a webview hop, and the UI stays the single owner of
quantize. Only jog, faders, knobs and the tempo slider are fast.

So the fast path is exactly: jog (scratch, bend, search), tempo slider, the
mixer strip, the cue bus, and key shift. Everything with a beat-grid opinion
is slow.

## State the host needs

- From the engine (`Engine::snapshot`, already polled by the tick thread):
  playing, loaded, loop, tempo, key shift, meters. Enough for play/loop/VU
  LEDs and the jog animation.
- From the UI (`perform_leds` command, called by the bridge when its state
  changes): hot cue slots set, sync on, CUE, pad mode, a LOOP IN waiting for
  its OUT. One call per change, never per tick. PFL and the tempo range are
  the host's own.

## Hot-plug and lifecycle

The host polls `midir` ports every 2 s while no controller is connected
(cheap: port enumeration, no I/O), opens the first port whose name matches a
known map, asks once for every knob and fader position, sends the keep-alive
at 200 ms, and writes the full LED state. A
disconnect (send error) returns to polling. The keep-alive thread is the
RX3 lease pattern in `src-tauri/src/rx3_link.rs`.

## LIBRARY and PERFORM

The switch in the top bar, and command + E (rebindable in the Keyboard pane).

| | PERFORM | LIBRARY |
| --- | --- | --- |
| Drawn | 2 PLAYER; Information, My Tag, sub-browser and palette closed | The layout and panels it was left with |
| Mounted | Both decks and the mixer | The same after PERFORM (`parked`), so the set plays on and the controller still works |

A connected controller lights a dot on PERFORM. It never switches by itself.
PERFORM survives a restart, with the library's arrangement behind it.

## Not changing

- `useHotCues`, `deckQuantize.ts`, `sync.ts`: untouched. `Player.tsx` has only
  the hook lines `docs/fork.md` lists: they publish its state to
  `src/perform/deckState.ts` and register `cueRelease`.
- The tick thread and `deck:tick` event: the bridge listens to the same event
  the view does.
