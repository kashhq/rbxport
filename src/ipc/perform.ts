/**
 * The controller host's IPC: `perform_status`, `perform_leds`,
 * `perform_resync` and the `perform:event` stream (see `src/perform/types.ts` for the contract),
 * `stick_cue_edit`, the cue edits on a USB track, and
 * `export_playlist_to_serato` and `export_tracks_to_serato`, the Serato exports.
 *
 * Kept out of the `Backend` interface on purpose: this is the fork's surface
 * (`docs/fork.md`), and adding it to `Backend` would mean editing upstream's
 * types, client and mock together. Outside Tauri there is no controller, so
 * every call is a no-op that resolves at once.
 */
import type { PerformEvent, PerformLeds, PerformStatus, StickCueEdit } from "@/perform/types";
import { tauriInvoke } from "./invoke";
import type { DeviceTrackSource, ExportReport } from "./types";

// The same test `client.ts` makes: the mock backend runs exactly when this is false.
const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const NO_CONTROLLER: PerformStatus = { connected: null };

export async function performStatus(): Promise<PerformStatus> {
  if (!isTauri) return NO_CONTROLLER;
  const invoke = await tauriInvoke();
  return invoke<PerformStatus>("perform_status");
}

export async function performLeds(leds: PerformLeds): Promise<void> {
  if (!isTauri) return;
  const invoke = await tauriInvoke();
  await invoke<void>("perform_leds", { leds });
}

/**
 * Puts the connected controller's knobs and faders back on the engine, after
 * upstream's mixer strip has set it to flat. Nothing without a controller.
 *
 * Used by: `MixerStrip.tsx`, after each of its resets has landed.
 */
export async function performResync(): Promise<void> {
  if (!isTauri) return;
  const invoke = await tauriInvoke();
  await invoke<void>("perform_resync");
}

/** Used by: `src/perform/stickCues.ts`, which queues these per stick. */
export async function stickCueEdit(track: string, source: DeviceTrackSource, edit: StickCueEdit): Promise<void> {
  if (!isTauri) throw new Error("Cues on a USB can only be saved in the desktop app.");
  const invoke = await tauriInvoke();
  await invoke<void>("stick_cue_edit", { track, source, edit });
}

/** Used by: `src/perform/seratoExport.ts`. Reports as upstream's `exportPlaylist` does. */
export async function exportPlaylistToSerato(playlist: string, destination: string): Promise<ExportReport> {
  if (!isTauri) throw new Error("A Serato export can only be written in the desktop app.");
  const invoke = await tauriInvoke();
  return invoke<ExportReport>("export_playlist_to_serato", { playlist, destination });
}

/** Used by: `src/perform/seratoExport.ts`. Reports as upstream's `exportTracksToDevice` does. */
export async function exportTracksToSerato(tracks: readonly string[], destination: string): Promise<ExportReport> {
  if (!isTauri) throw new Error("A Serato export can only be written in the desktop app.");
  const invoke = await tauriInvoke();
  return invoke<ExportReport>("export_tracks_to_serato", { tracks, destination });
}

/** Resolves to the unsubscribe once the listener is in place. */
export async function onPerformEvent(listener: (event: PerformEvent) => void): Promise<() => void> {
  if (!isTauri) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<PerformEvent>("perform:event", (event) => listener(event.payload));
}
