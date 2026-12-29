// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Backend, Cue, DeviceTrackSource } from "@/ipc/types";
import { __setBackend } from "@/ipc/client";
import { useHotCues, type HotCueActions } from "@/views/player/useHotCues";
import type { CueEdits } from "@/views/player/useCueWriter";
import type { StickCueEdit } from "./types";
import { identifyStickCues, stickCueEdits } from "./stickCues";

const sent = vi.hoisted(() => vi.fn<(track: string, source: unknown, edit: unknown) => Promise<void>>());
vi.mock("@/ipc/perform", () => ({ stickCueEdit: sent }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const TRACK = "file:/Volumes/USB/Contents/a.mp3";
const source = (path = "/Volumes/USB"): DeviceTrackSource => ({ path, format: "deviceLibrary", trackId: 7 });
const cue = (letter: string, positionMs: number, outMs = 0): Cue =>
  ({ id: "", letter, positionMs, outMs, memory: letter === "", colour: null });
const editsSent = () => sent.mock.calls.map((call) => call[2] as StickCueEdit);
const settle = () => act(async () => { for (let i = 0; i < 12; i++) await Promise.resolve(); });

beforeEach(() => { sent.mockReset().mockResolvedValue(undefined); });

describe("identifyStickCues", () => {
  it("names each cue by its slot and points, and leaves library cues alone", () => {
    const cues = [cue("A", 1000), cue("", 2000, 3000), cue("", 2000, 3000)];
    const ids = identifyStickCues(cues, source()).map((c) => c.id);
    expect(ids).toEqual(["stick:1:1000::0", "stick:0:2000:3000:0", "stick:0:2000:3000:1"]);
    expect(identifyStickCues(cues, undefined)).toBe(cues);
  });
});

describe("stickCueEdits", () => {
  const edits = () => stickCueEdits({} as CueEdits, TRACK, source());

  it("sends each edit with the cue its id names", async () => {
    const [hot, memory] = identifyStickCues([cue("D", 1000), cue("", 2000, 3000)], source());
    await edits().addCue(TRACK, { hot: "B" }, 500);
    await edits().addLoop(TRACK, "memory", 500, 750, 0.5);
    await edits().addLoop(TRACK, { hot: "H" }, 500, 2500, 4);
    await edits().moveHotCue(hot!.id, "A");
    await edits().setCueColour(hot!.id, null);
    await edits().setCueComment(memory!.id, "Loop");
    await edits().deleteCue(memory!.id);
    const d = { slot: 4, inMs: 1000, outMs: null };
    const loop = { slot: 0, inMs: 2000, outMs: 3000 };
    expect(editsSent()).toEqual([
      { kind: "add", cue: { slot: 2, inMs: 500, outMs: null }, beatLoop: null },
      { kind: "add", cue: { slot: 0, inMs: 500, outMs: 750 }, beatLoop: [1, 2] },
      { kind: "add", cue: { slot: 8, inMs: 500, outMs: 2500 }, beatLoop: [4, 1] },
      { kind: "slot", cue: d, to: 1 },
      { kind: "colour", cue: d, colour: null },
      { kind: "comment", cue: loop, comment: "Loop" },
      { kind: "delete", cues: [loop] },
    ]);
  });

  it("refuses an id that is not a stick cue's", async () => {
    await expect(edits().deleteCue("123456")).rejects.toThrow(/not on this USB/);
    expect(sent).not.toHaveBeenCalled();
  });

  it("carries on with the next edit after one is refused", async () => {
    sent.mockRejectedValueOnce(new Error("full"));
    const first = edits().addCue(TRACK, "memory", 1);
    const second = edits().addCue(TRACK, "memory", 1000);
    await expect(first).rejects.toThrow("full");
    await second;
    expect(sent).toHaveBeenCalledTimes(2);
  });

  it("does not hold one stick up for another", async () => {
    sent.mockReturnValueOnce(new Promise(() => {}));
    void stickCueEdits({} as CueEdits, TRACK, source("/Volumes/SLOW")).addCue(TRACK, "memory", 1);
    await stickCueEdits({} as CueEdits, TRACK, source("/Volumes/OTHER")).addCue(TRACK, "memory", 1);
    expect(sent).toHaveBeenCalledTimes(2);
  });
});

describe("the hot cue pads on a stick track", () => {
  let root: Root;
  let pads: HotCueActions;
  afterEach(() => { act(() => root.unmount()); __setBackend(null); });

  function mount(cues: Cue[]) {
    __setBackend({ edits: {} } as unknown as Backend);
    const from = source("/Volumes/PADS");
    const Deck = () => {
      pads = useHotCues({
        trackId: TRACK, deviceSource: from, cues: identifyStickCues(cues, from), positionSeconds: () => 4,
        // The library being locked says nothing about the stick.
        readOnly: true, seek: () => {}, play: () => {}, quantiseTo: null,
      });
      return null;
    };
    root = createRoot(document.createElement("div"));
    act(() => root.render(<Deck />));
  }

  it("saves two pads pressed while the first is still being written, in order", async () => {
    let finish: () => void = () => {};
    sent.mockReturnValueOnce(new Promise<void>((resolve) => { finish = resolve; }));
    mount([]);
    expect(pads.canEdit).toBe(true);
    act(() => { pads.press("A"); pads.press("A"); pads.press("B"); });
    await settle();
    expect(sent).toHaveBeenCalledTimes(1);
    finish();
    await settle();
    expect(editsSent().map((edit) => edit.kind === "add" && edit.cue.slot)).toEqual([1, 2]);
  });

  it("clears a set pad", async () => {
    mount([cue("C", 9000)]);
    act(() => pads.clear("C"));
    await settle();
    expect(editsSent()).toEqual([{ kind: "delete", cues: [{ slot: 3, inMs: 9000, outMs: null }] }]);
  });
});
