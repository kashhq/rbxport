/**
 * Cue edits on a track played from a rekordbox USB (docs/perform/stick-cues.md).
 *
 * The player's cue hooks address a cue by its `djmdCue` id. A cue on a stick
 * has none, so `identifyStickCues` gives it one made of its slot and points,
 * and `stickCueEdits` answers the same edit calls by sending those to
 * `stick_cue_edit`, which looks the cue up again on the stick.
 *
 * Used by: `useTrackCues.ts` (ids) and `useCueWriter.ts` (edits).
 */
import type { Cue, CueKind, DeviceTrackSource } from "@/ipc/types";
import { stickCueEdit } from "@/ipc/perform";
import type { CueEdits } from "@/views/player/useCueWriter";
import type { StickCue, StickCueEdit } from "./types";

const PREFIX = "stick:";

/** 0 for a memory cue, 1 to 16 for hot cues A to P. */
function slotOf(kind: CueKind): number {
  return kind === "memory" ? 0 : kind.hot.charCodeAt(0) - "A".charCodeAt(0) + 1;
}

/** Gives a stick track's cues ids the edits below can address. */
export function identifyStickCues(cues: Cue[], source: DeviceTrackSource | undefined): Cue[] {
  if (!source) return cues;
  const seen = new Map<string, number>();
  return cues.map((cue) => {
    // No letter is a memory cue, or a slot past P that no edit can name.
    const slot = cue.letter ? slotOf({ hot: cue.letter }) : 0;
    const out = cue.outMs > cue.positionMs ? cue.outMs : "";
    const base = `${PREFIX}${slot}:${cue.positionMs}:${out}`;
    // The count only keeps two identical cues apart in a list.
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return { ...cue, id: `${base}:${count}` };
  });
}

function parseId(id: string): StickCue {
  const [slot, inMs, outMs] = id.slice(PREFIX.length).split(":");
  if (!id.startsWith(PREFIX) || !slot || !inMs) throw new Error("That cue is not on this USB. Reload the track.");
  return { slot: Number(slot), inMs: Number(inMs), outMs: outMs ? Number(outMs) : null };
}

/** A loop's length as rekordbox holds it: 4 beats is 4/1, half a beat 1/2. */
function beatLoop(beats: number | undefined): [number, number] | null {
  if (beats === undefined) return null;
  return beats >= 1 ? [beats, 1] : [1, Math.round(1 / beats)];
}

/**
 * Edits waiting for each stick, by its path. A write to a USB is flushed to
 * the device and can take long enough for the next pad press to arrive, so
 * presses queue rather than being dropped as `useCueWriter` drops them for
 * the library. One queue a stick, because one publication at a time can hold
 * its lease, whichever deck the edit came from.
 */
const queues = new Map<string, { last: string; tail: Promise<void> }>();

function enqueue(track: string, source: DeviceTrackSource, edit: StickCueEdit): Promise<void> {
  const queued = queues.get(source.path);
  const key = JSON.stringify([track, source.format, source.trackId, edit]);
  // A held key repeats the edit that is already waiting.
  if (queued?.last === key) return queued.tail;
  const run = () => stickCueEdit(track, source, edit);
  const entry = { last: key, tail: queued ? queued.tail.then(run, run) : run() };
  queues.set(source.path, entry);
  const done = () => { if (queues.get(source.path) === entry) queues.delete(source.path); };
  entry.tail.then(done, done);
  return entry.tail;
}

/** `edits` with its cue calls going to the stick `track` was loaded from. */
export function stickCueEdits(edits: CueEdits, track: string, source: DeviceTrackSource): CueEdits {
  const send = (edit: StickCueEdit) => enqueue(track, source, edit);
  const unsupported = (message: string) => () => Promise.reject(new Error(message));
  const add = async (cue: StickCue, beats?: number) => {
    await send({ kind: "add", cue, beatLoop: beatLoop(beats) });
    return "";
  };
  return {
    ...edits,
    addCue: (_track, kind, positionMs) => add({ slot: slotOf(kind), inMs: positionMs, outMs: null }),
    addLoop: (_track, kind, inMs, outMs, beats) => add({ slot: slotOf(kind), inMs, outMs }, beats),
    deleteCue: async (cue) => send({ kind: "delete", cues: [parseId(cue)] }),
    clearDuplicateHotCue: async (_track, _letter, expected) => send({ kind: "delete", cues: expected.map(parseId) }),
    moveHotCue: async (cue, letter) => send({ kind: "slot", cue: parseId(cue), to: slotOf({ hot: letter }) }),
    setCueColour: async (cue, colour) => send({ kind: "colour", cue: parseId(cue), colour }),
    setCueComment: async (cue, comment) => send({ kind: "comment", cue: parseId(cue), comment }),
    // Nothing in the player moves a cue in time, and a stick's Active Loop is
    // not read back for the button to show, so neither is offered here.
    moveCue: unsupported("A cue on a USB cannot be moved. Clear it and set it again."),
    setActiveLoop: unsupported("The Active Loop of a track on a USB can only be set in the library. Set it there, then sync."),
  };
}
