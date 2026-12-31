import { describe, expect, it, vi } from "vitest";
import type { ExportReport } from "@/ipc/types";
import { agreeToBoth, exportPlaylistToSerato, exportSteps, exportTracksToSerato, stickOf, withSerato, writesRekordbox } from "./seratoExport";

const t = (text: string, values: Readonly<Record<string, string | number>> = {}) =>
  text.replace(/\{(\w+)\}/g, (_, key: string) => String(values[key]));
const report = (over: Partial<ExportReport> = {}): ExportReport => ({
  tracks: 1, playlists: 1, bytesCopied: 0, analysisFiles: 0, reused: 0, removed: 0, tracksAdded: 1, tracksUpdated: 0,
  playlistsAdded: 1, playlistsRemoved: 0, skipped: [], failed: [], verified: true, ...over,
});
const [rekordbox, serato, both] = withSerato([{ id: "/Volumes/TEST", name: "TEST" }]).map((target) => target.id) as [string, string, string];

/** What `App.tsx` does with the steps. */
async function run(target: string, items: string[], writeRekordbox: (item: string) => Promise<ExportReport>, writeSerato: (item: string) => Promise<ExportReport>) {
  let said = "";
  for (const step of exportSteps(target, "TEST", items, writeSerato, t)) said = step.say(await step.run(() => writeRekordbox(step.item)));
  return said;
}

describe("the export targets", () => {
  it("names the format of every choice", () => {
    const targets = withSerato([{ id: "/Volumes/TEST", name: "TEST" }]);
    expect(targets.map((target) => target.name)).toEqual(["TEST (rekordbox)", "TEST (Serato)", "TEST (rekordbox + Serato)"]);
    expect(targets.map((target) => stickOf(target.id))).toEqual(["/Volumes/TEST", "/Volumes/TEST", "/Volumes/TEST"]);
    expect(targets.map((target) => writesRekordbox(target.id))).toEqual([true, false, true]);
  });

  it("writes one format or the other, and both only when asked, all of Serato first", async () => {
    const wrote: string[] = [];
    const write = (format: string) => (item: string) => { wrote.push(`${format} ${item}`); return Promise.resolve(report()); };
    for (const target of [rekordbox, serato, both]) {
      wrote.length = 0;
      await run(target, ["1", "2"], write("rekordbox"), write("serato"));
      expect(wrote).toEqual(target === rekordbox ? ["rekordbox 1", "rekordbox 2"]
        : target === serato ? ["serato 1", "serato 2"] : ["serato 1", "serato 2", "rekordbox 1", "rekordbox 2"]);
    }
  });

  it("keeps a problem in the first format in what is said at the end", async () => {
    const said = await run(both, ["1"], () => Promise.resolve(report()), () => Promise.resolve(report({ failed: ["x"] })));
    expect(said).toMatch(/^TEST \(Serato\): .*1 track failed\. TEST \(rekordbox\): /);
  });

  it("writes nothing for rekordbox when Serato refuses, and says what is done when rekordbox does", async () => {
    const second = vi.fn(() => Promise.resolve(report()));
    await expect(run(both, ["1"], second, () => Promise.reject(new Error("Quit Serato")))).rejects.toThrow(/^Quit Serato$/);
    expect(second).not.toHaveBeenCalled();
    await expect(run(both, ["1"], () => Promise.reject(new Error("Full")), second)).rejects.toThrow("The Serato export is done, but the rekordbox one was not finished: Full");
    const stop = Object.assign(new Error("Export stopped."), { kind: "cancelled" });
    await expect(run(both, ["1"], () => Promise.reject(stop), second)).rejects.toBe(stop);
    await expect(run(rekordbox, ["1"], () => Promise.reject(new Error("Full")), second)).rejects.toThrow(/^Full$/);
  });

  it("warns of the second copy for both only, and No stops the export", async () => {
    const confirm = vi.fn(() => Promise.resolve(false));
    await agreeToBoth(rekordbox, "TEST", { confirm }, t);
    await agreeToBoth(serato, "TEST", { confirm }, t);
    expect(confirm).not.toHaveBeenCalled();
    await expect(agreeToBoth(both, "TEST", { confirm }, t)).rejects.toMatchObject({ kind: "cancelled" });
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining("twice the space"), expect.anything());
    confirm.mockResolvedValueOnce(true);
    await agreeToBoth(both, "TEST", { confirm }, t);
  });

  it("says so outside the desktop app instead of pretending", async () => {
    await expect(exportPlaylistToSerato("1", "/Volumes/TEST")).rejects.toThrow("desktop app");
    await expect(exportTracksToSerato(["1"], "/Volumes/TEST")).rejects.toThrow("desktop app");
  });
});
