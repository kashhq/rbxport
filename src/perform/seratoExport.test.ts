import { describe, expect, it } from "vitest";
import { exportToSerato, isSeratoTarget, stickOf, withSerato } from "./seratoExport";

describe("the Serato export targets", () => {
  it("offers each stick for rekordbox first, then for Serato", () => {
    const targets = withSerato([{ id: "/Volumes/TEST", name: "TEST" }]);
    expect(targets.map((target) => target.name)).toEqual(["TEST", "TEST (Serato)"]);
    expect(targets.map((target) => isSeratoTarget(target.id))).toEqual([false, true]);
    expect(targets.map((target) => stickOf(target.id))).toEqual(["/Volumes/TEST", "/Volumes/TEST"]);
  });

  it("says so outside the desktop app instead of pretending", async () => {
    await expect(exportToSerato("1", "/Volumes/TEST")).rejects.toThrow("desktop app");
  });
});
