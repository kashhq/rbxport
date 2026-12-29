/**
 * LIBRARY and PERFORM as a state machine: every transition is here, pure, and
 * `usePerformMode.ts` carries it out on App.tsx's state.
 *
 * PERFORM is upstream's 2 PLAYER with the side panels closed. It remembers
 * the library's arrangement to put back. LIBRARY after a set is `parked`: the
 * window shows the library's own layout while both decks and the mixer stay
 * mounted. Upstream unmounts what a layout does not draw, which pauses deck B,
 * puts the trims, EQ and crossfader back to flat, and leaves the
 * controller's buttons for that deck with nothing to answer them.
 */
import { asLayout, hidesSecondDeck, type PlayerLayout } from "@/lib/layout";

export const PANELS = ["info", "myTag", "sub", "palette"] as const;
export type Panel = (typeof PANELS)[number];
export type Panels = Readonly<Record<Panel, boolean>>;

/** What the window draws: upstream's layout, and which side panels are open. */
export interface Arrangement {
  layout: PlayerLayout;
  panels: Panels;
}

export type ModeState =
  | { mode: "library"; parked: boolean }
  | { mode: "perform"; library: Arrangement };

export interface Transition {
  state: ModeState;
  /** What the window should draw now. */
  show: Arrangement;
}

const ALL_CLOSED: Panels = { info: false, myTag: false, sub: false, palette: false };
const PERFORM_ARRANGEMENT: Arrangement = { layout: "two", panels: ALL_CLOSED };

export const LIBRARY: ModeState = { mode: "library", parked: false };

/** The switch and its key: to the other mode. */
export function toggled(state: ModeState, now: Arrangement): Transition {
  if (state.mode === "perform") return { state: { mode: "library", parked: true }, show: state.library };
  return { state: { mode: "perform", library: now }, show: PERFORM_ARRANGEMENT };
}

/**
 * A layout picked from the menu or by its key. Null leaves it to upstream's
 * own `changeLayout`, with no change of mode.
 *
 * In PERFORM any layout but 2 PLAYER is a way back to the library, and the
 * decks play on. In LIBRARY, going from a visible 2 PLAYER to a smaller
 * layout is upstream's own switch, which pauses deck B, so nothing is parked
 * any more.
 */
export function layoutChosen(state: ModeState, now: Arrangement, next: PlayerLayout): Transition | null {
  if (state.mode === "perform") {
    if (next === "two") return { state, show: now };
    return { state: { mode: "library", parked: true }, show: { layout: next, panels: state.library.panels } };
  }
  if (state.parked && hidesSecondDeck(now.layout, next)) return { state: LIBRARY, show: { ...now, layout: next } };
  return null;
}

/** The layout whose decks are mounted, which while parked is more than is drawn. */
export function stageOf(state: ModeState, layout: PlayerLayout): PlayerLayout {
  return state.mode === "library" && state.parked ? "two" : layout;
}

const STORAGE_KEY = "rbxport.perform.mode";

/** What to keep across a restart: null in LIBRARY, since nothing plays then. */
export function saveMode(state: ModeState): void {
  try {
    if (state.mode === "perform") localStorage.setItem(STORAGE_KEY, JSON.stringify(state.library));
    else localStorage.removeItem(STORAGE_KEY);
  } catch (error) {
    console.warn("perform: the mode could not be saved", error);
  }
}

/**
 * The mode the window closed in. PERFORM only when upstream's session came
 * back in 2 PLAYER too: the two are stored apart, and a mode that disagrees
 * with the window would switch the wrong way.
 */
export function restoreMode(layout: PlayerLayout): ModeState {
  if (layout !== "two") return LIBRARY;
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null");
    if (typeof stored !== "object" || stored === null) return LIBRARY;
    const { layout: was, panels } = stored as { layout?: unknown; panels?: Partial<Record<Panel, unknown>> | null };
    const open = (panel: Panel) => panels?.[panel] === true;
    return {
      mode: "perform",
      library: {
        layout: asLayout(was),
        panels: { info: open("info"), myTag: open("myTag"), sub: open("sub"), palette: open("palette") },
      },
    };
  } catch {
    return LIBRARY;
  }
}
