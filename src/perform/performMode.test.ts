/** @vitest-environment jsdom */
import { beforeEach, describe, expect, it } from "vitest";

import { layoutChosen, LIBRARY, restoreMode, saveMode, stageOf, toggled, type Arrangement } from "./performMode";

const library: Arrangement = { layout: "one", panels: { info: true, myTag: false, sub: true, palette: false } };
const performing = toggled(LIBRARY, library);

describe("switching", () => {
  it("goes to two decks with the panels closed, and back to what was there", () => {
    expect(performing.show).toEqual({ layout: "two", panels: { info: false, myTag: false, sub: false, palette: false } });
    // A panel opened during the set does not follow into the library.
    const during = { ...performing.show, panels: { ...performing.show.panels, palette: true } };
    expect(toggled(performing.state, during)).toEqual({ state: { mode: "library", parked: true }, show: library });
  });

  it("keeps both decks mounted in the library after a set, and only then", () => {
    const back = toggled(performing.state, performing.show);
    expect(stageOf(back.state, "browser")).toBe("two");
    expect(stageOf(LIBRARY, "browser")).toBe("browser");
  });
});

describe("picking a layout", () => {
  it("leaves PERFORM without unparking the decks", () => {
    expect(layoutChosen(performing.state, performing.show, "browser")).toEqual({
      state: { mode: "library", parked: true }, show: { layout: "browser", panels: library.panels },
    });
  });

  it("is upstream's in LIBRARY, and unparks when it hides a visible deck B", () => {
    const parked = { mode: "library", parked: true } as const;
    expect(layoutChosen(LIBRARY, library, "browser")).toBeNull();
    expect(layoutChosen(parked, library, "browser")).toBeNull();
    expect(layoutChosen(parked, { ...library, layout: "two" }, "one")?.state).toEqual(LIBRARY);
  });
});

describe("a restart", () => {
  beforeEach(() => localStorage.clear());

  it("comes back in PERFORM with the library behind it", () => {
    saveMode(performing.state);
    expect(restoreMode("two")).toEqual(performing.state);
  });

  it("is LIBRARY when the window disagrees, the store is broken, or the set was over", () => {
    saveMode(performing.state);
    expect(restoreMode("one")).toEqual(LIBRARY);
    localStorage.setItem("rbxport.perform.mode", "{");
    expect(restoreMode("two")).toEqual(LIBRARY);
    localStorage.setItem("rbxport.perform.mode", '{"layout":7,"panels":null}');
    expect(restoreMode("two")).toMatchObject({ mode: "perform", library: { layout: "one", panels: { info: false } } });
    saveMode({ mode: "library", parked: true });
    expect(restoreMode("two")).toEqual(LIBRARY);
  });
});
