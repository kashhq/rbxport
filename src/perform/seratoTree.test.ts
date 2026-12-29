import { describe, expect, it } from "vitest";

import type { DeviceLibrary, TreeNode } from "@/ipc/types";
import { canEditDeviceNode, deviceDropPath, deviceNodeId, deviceSource, parseDeviceNodeId, withDeviceLibraries } from "@/lib/deviceLibrary";
import { cueWriteReason } from "@/views/player/useCueWriter";

const stick: TreeNode = { id: "device:/Volumes/SET", name: "SET", kind: "device", depth: 0 };
const crates: DeviceLibrary = {
  format: "serato",
  tracks: 9,
  nodes: [
    { id: "1", parentId: "0", name: "House", folder: false, depth: 0, count: 4 },
    { id: "2", parentId: "1", name: "Deep", folder: false, depth: 1, count: 2 },
  ],
};
const rekordbox: DeviceLibrary = { format: "oneLibrary", tracks: 3, nodes: [], logical: true, editRevision: "r1" };

const under = (libraries: DeviceLibrary[]) => withDeviceLibraries([stick], new Map([["/Volumes/SET", libraries]]));

describe("a Serato library in the Devices tree", () => {
  it("round-trips its node ids", () => {
    const ref = { path: "/Volumes/SET", format: "serato" as const, role: "node" as const, id: "2" };
    expect(parseDeviceNodeId(deviceNodeId(ref))).toEqual(ref);
  });

  it("sits directly under the stick, alone or beside a rekordbox library", () => {
    const shape = [["Serato", 1], ["All Tracks", 2], ["Playlists", 2], ["House", 3], ["Deep", 4]];
    expect(under([crates]).slice(1).map((n) => [n.name, n.depth])).toEqual(shape);
    expect(under([rekordbox, crates]).slice(-5).map((n) => [n.name, n.depth])).toEqual(shape);
    // The rekordbox library's own copy stays under the diagnostics.
    expect(under([rekordbox, crates]).find((n) => n.name === "OneLibrary")?.depth).toBe(2);
  });

  it("opens a crate, and takes no edit or drop", () => {
    const nodes = under([rekordbox, crates]).slice(-5);
    expect(deviceSource(nodes[4] as TreeNode)).toMatchObject({ kind: "device", format: "serato", playlist: "2" });
    expect(nodes.some((n) => canEditDeviceNode(n))).toBe(false);
    expect(cueWriteReason("file:/Volumes/SET/a.mp3", false, { path: "/Volumes/SET", format: "serato", trackId: 1 })).toBe("Cues on a Serato USB are read-only.");
    expect(nodes.every((n) => deviceDropPath(n, "tracks") === null)).toBe(true);
  });
});
