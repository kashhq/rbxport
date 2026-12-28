/**
 * @vitest-environment jsdom
 *
 * CALL, RELOOP and LOOP IN against upstream's real Player: the controller
 * event goes in, the engine's calls come out. A sync that drops or misplaces
 * a hook line in `Player.tsx` fails here.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { createMockBackend } from "@/ipc/backend-mock";
import { __setBackend } from "@/ipc/client";
import type { Cue, DeckEvent, DeckTick, RowDto, Tick } from "@/ipc/types";
import { DEFAULT_PREFERENCES } from "@/lib/preferences";
import { PreferencesProvider } from "@/store/usePreferences";
import { Player } from "@/views/player/Player";
import { __resetPerformDeckState, performDeckState } from "./deckState";
import type { PerformButton } from "./types";
import { routePerformEvent } from "./usePerformBridge";

const RATE = 44_100;
const LENGTH = RATE * 40;
const EMPTY: DeckTick = {
  frames: 0, totalFrames: 0, generation: 0, playing: false, loaded: false, loadId: 0, tempo: 1, masterTempo: false,
  keyShift: 0, startInFrames: 0, loopInFrames: 0, loopOutFrames: 0, looping: false,
};
const TICK: Tick = { a: EMPTY, b: EMPTY, sampleRate: RATE, peakLeft: 0, peakRight: 0, master: 1, reduction: 0, shiftsKey: true };
const ROW: RowDto = {
  id: "10000", title: "Loop fixture", trackNo: 1, artist: "", album: "", genre: "", label: "", comment: "",
  bpmX100: 12_000, key: "", durationSec: 40, rating: 0, analysed: 1, dateAdded: "", releaseDate: "",
  hotCues: [], artworkHue: 0, hasArtwork: false,
};
const MEMORY: Cue[] = [4_000, 12_000].map((positionMs) => ({
  id: String(positionMs), positionMs, outMs: 0, letter: "", memory: true, colour: null,
}));

/** A beat every 500 ms, as `parseBeatGrid` reads them: time, number, tempo. */
function beatBytes(): Uint8Array {
  const view = new DataView(new ArrayBuffer(80 * 7));
  for (let beat = 0; beat < 80; beat += 1) {
    view.setUint32(beat * 7, beat * 500, true);
    view.setUint8(beat * 7 + 4, (beat % 4) + 1);
    view.setUint16(beat * 7 + 5, 12_000, true);
  }
  return new Uint8Array(view.buffer);
}

const done = () => Promise.resolve();
// A macrotask, because the loop calls go through a promise queue of their own.
const flush = (update: () => void) => act(async () => { update(); await new Promise((resolve) => setTimeout(resolve, 0)); });

let root: Root;
let host: HTMLElement;
let loadId: number;
let tick: (tick: Tick) => void;
const setLoop = vi.fn(done);
const loopActive = vi.fn(done);
const seek = vi.fn(done);

const report = (fields: Partial<DeckTick>) => flush(() => tick({
  ...TICK, a: { ...EMPTY, loaded: true, loadId, generation: 9, totalFrames: LENGTH, ...fields },
}));
const press = (button: PerformButton, shift = false) =>
  flush(() => routePerformEvent({ kind: "button", deck: "a", button, shift, pressed: true }, new Set()));

beforeEach(async () => {
  __resetPerformDeckState();
  for (const spy of [setLoop, loopActive, seek]) spy.mockClear();
  let onLoad = (_event: DeckEvent) => {};
  __setBackend({
    ...createMockBackend({ trackCount: 4 }),
    deckState: () => Promise.resolve(TICK),
    deckLoad: (_deck, _track, id) => { loadId = id; return done(); },
    deckPlay: done, deckPause: done, deckMasterTempo: done, deckKeyShift: done, deckTempo: done,
    deckSeek: seek, deckSetLoop: setLoop, deckLoopActive: loopActive,
    trackBeats: () => Promise.resolve(beatBytes()),
    trackCues: () => Promise.resolve(MEMORY),
    onDeckTick: (listener) => { tick = listener; return () => undefined; },
    onDeckEvent: (listener) => { onLoad = listener; return () => undefined; },
  });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  await flush(() => root.render(
    <PreferencesProvider value={{ preferences: DEFAULT_PREFERENCES, update: vi.fn(), reset: vi.fn() }}>
      <Player deck="a" track={ROW} />
    </PreferencesProvider>,
  ));
  await flush(() => onLoad({ deck: "a", loadId, totalFrames: LENGTH, sampleRate: RATE, message: null }));
  await report({});
  seek.mockClear();
});

afterEach(async () => {
  await flush(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  __setBackend(null);
});

it("starts a 4 beat loop from RELOOP, then exits and re-enters that loop", async () => {
  await press("reloop");
  expect(setLoop).toHaveBeenCalledTimes(1);
  const [, from, to] = setLoop.mock.calls[0] as unknown as [string, number, number];
  expect(to - from).toBeCloseTo(2_000, 0); // Four beats at 120 BPM.
  // No tick in between: a second press right away must exit, not loop again.
  await press("reloop");
  expect(loopActive).toHaveBeenLastCalledWith("a", false);
  await press("reloop");
  expect(loopActive).toHaveBeenLastCalledWith("a", true);
  expect(setLoop).toHaveBeenCalledTimes(1);
});

it("steps through memory cues with CALL, and halves the loop once one plays", async () => {
  await press("callForward");
  expect(seek).toHaveBeenLastCalledWith("a", 4_000);
  expect(setLoop).not.toHaveBeenCalled();
  seek.mockClear();
  await report({ loopInFrames: RATE * 4, loopOutFrames: RATE * 8, looping: true });
  await press("callBack");
  expect(setLoop).toHaveBeenLastCalledWith("a", 4_000, 6_000);
  expect(seek).not.toHaveBeenCalledWith("a", 4_000);
});

it("reports LOOP IN as waiting until OUT, and not for a loop that is set", async () => {
  await press("loopIn");
  expect(performDeckState().a).toMatchObject({ loopPending: true, loop: "none" });
  await report({ frames: RATE * 2, generation: 10 });
  await press("loopOut");
  expect(performDeckState().a).toMatchObject({ loopPending: false, loop: "active" });
});
