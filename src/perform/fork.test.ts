// @vitest-environment node
/**
 * Performance mode stays an add-on: runs `scripts/fork/upstream.mjs check` on
 * this tree, and pins the rules it applies. Here rather than beside the
 * script because `pnpm test` only collects `src/`.
 */
import { join } from "node:path";
import { describe, expect, it } from "vitest";

// @ts-expect-error a plain node script, without types
import { check as untypedCheck, isListed as untypedIsListed, syncedCommit as untypedSyncedCommit, unmarked as untypedUnmarked } from "../../scripts/fork/upstream.mjs";

const check = untypedCheck as (root: string) => string[];
const isListed = untypedIsListed as (forkDoc: string, file: string) => boolean;
const syncedCommit = untypedSyncedCommit as (forkDoc: string) => string;
const unmarked = untypedUnmarked as (file: string, diff: string) => string[];

describe("the fork's diff against upstream", () => {
  it("is marked and listed, line by line", () => {
    expect(check(join(import.meta.dirname, "../.."))).toEqual([]);
  });

  it("refuses an unmarked line, even beside a marked one", () => {
    const diff = "@@ -1 +1,2 @@\n-old\n+new // FLX: ours\n+stray\n";
    expect(unmarked("src/a.ts", diff)).toEqual(["src/a.ts:1: no FLX: marker: stray"]);
  });

  it("refuses deleting upstream code with nothing in its place", () => {
    expect(unmarked("src/a.ts", "@@ -4 +3,0 @@\n-gone\n")).toEqual(["src/a.ts:3: deletes upstream code: gone"]);
  });

  it("takes one marker per Markdown hunk and none in the lockfile", () => {
    expect(unmarked("a.md", "@@ -1,0 +2,2 @@\n+## Ours <!-- FLX: -->\n+| row |\n")).toEqual([]);
    expect(unmarked("a.md", "@@ -1,0 +2 @@\n+| row |\n")).toHaveLength(1);
    expect(unmarked("Cargo.lock", "@@ -1,0 +2 @@\n+name\n")).toEqual([]);
  });

  it("reads the listed paths and the synced commit from the document", () => {
    const doc = "| `src/perform/` | ours |\n- `src/a.ts`: one line\n| https://x.test/u.git (`main`) | tracking | v1.2.3 | 0123abcd |\n";
    expect([isListed(doc, "src/perform/x.ts"), isListed(doc, "src/a.ts"), isListed(doc, "src/ab.ts")]).toEqual([true, true, false]);
    expect(syncedCommit(doc)).toBe("0123abcd");
    expect(() => syncedCommit("nothing")).toThrow(/Sync record/);
  });
});
