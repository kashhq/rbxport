/**
 * App.tsx's side of the LIBRARY / PERFORM switch. App keeps owning its layout
 * and panels; this holds the mode and sets them on a switch (`performMode.ts`
 * decides to what). Registers the `togglePerformMode` command, which the
 * switch and its key both run.
 */
import { useEffect, useState } from "react";

import type { PlayerLayout } from "@/lib/layout";
import { useCommands } from "@/store/useCommands";
import styles from "./parked.module.css";
import { layoutChosen, PANELS, restoreMode, saveMode, stageOf, toggled, type Arrangement, type Panel, type Transition } from "./performMode";

export interface PerformModeOptions {
  layout: PlayerLayout;
  setLayout: (layout: PlayerLayout) => void;
  /** Each side panel's `useState` pair. */
  panels: Readonly<Record<Panel, readonly [boolean, (open: boolean) => void]>>;
}

export interface PerformMode {
  performing: boolean;
  /** The layout whose decks are mounted; `layout` is the one drawn. */
  stage: PlayerLayout;
  /** Added to the decks' own class: hides what is mounted but not drawn. */
  decksClass: string;
  /** Takes a layout choice; false leaves it to upstream's `changeLayout`. */
  chooseLayout: (next: PlayerLayout) => boolean;
}

export function usePerformMode({ layout, setLayout, panels }: PerformModeOptions): PerformMode {
  const [state, setState] = useState(() => restoreMode(layout));
  useEffect(() => saveMode(state), [state]);

  const now: Arrangement = {
    layout,
    panels: { info: panels.info[0], myTag: panels.myTag[0], sub: panels.sub[0], palette: panels.palette[0] },
  };
  const carryOut = ({ state: next, show }: Transition) => {
    setState(next);
    setLayout(show.layout);
    for (const panel of PANELS) panels[panel][1](show.panels[panel]);
  };

  useCommands({
    togglePerformMode: ({ repeat }) => {
      if (!repeat) carryOut(toggled(state, now));
      return true;
    },
  });

  const stage = stageOf(state, layout);
  const hidden = stage === layout ? "" : layout === "browser" ? styles.allHidden : styles.onlyDeckA;
  return {
    performing: state.mode === "perform",
    stage,
    decksClass: hidden ?? "",
    chooseLayout: (next) => {
      const transition = layoutChosen(state, now, next);
      if (transition === null) return false;
      carryOut(transition);
      // Leaving a visible 2 PLAYER in LIBRARY still runs upstream's pause.
      return state.mode === "perform";
    },
  };
}
