import { expect, test, type Page } from "@playwright/test";

const player = (page: Page) => page.getByRole("region", { name: "Preview player" });
const trackRows = (page: Page) => page.getByRole("row").filter({ has: page.getByRole("gridcell") });
const pad = (page: Page, letter: string) => player(page).locator('[aria-label="Hot cues"]').getByRole("button", { name: `Hot cue ${letter}`, exact: true });

/** Gives the mock's TEST stick a Serato library too, over its own tracks. */
async function addSerato(page: Page) {
  await page.evaluate(async () => {
    const moduleUrl = performance.getEntriesByType("resource").map((entry) => entry.name).find((url) => url.includes("/src/ipc/client.ts"));
    if (!moduleUrl) throw new Error("The active backend module was not loaded.");
    const { getBackend } = await import(/* @vite-ignore */ moduleUrl) as typeof import("../src/ipc/client");
    const backend = await getBackend();
    const serato = new Set<number>();
    const [libraries, open, rows] = [backend.deviceLibraries.bind(backend), backend.openView.bind(backend), backend.fetchRows.bind(backend)];
    backend.deviceLibraries = async (path) => [...await libraries(path), {
      format: "serato", tracks: 6, nodes: [
        { id: "2", parentId: "0", name: "House", folder: false, depth: 0, count: 3 },
        { id: "3", parentId: "2", name: "Deep", folder: false, depth: 1, count: 2 },
      ],
    }];
    backend.openView = async (spec) => {
      if (spec.source.kind !== "device" || spec.source.format !== "serato") return open(spec);
      const view = await open({ ...spec, source: { ...spec.source, format: "deviceLibrary" } });
      serato.add(view.viewId);
      return view;
    };
    backend.fetchRows = async (viewId, ...rest) => {
      const found = await rows(viewId, ...rest);
      if (!serato.has(viewId)) return found;
      return found.map((row) => row.deviceSource ? { ...row, deviceSource: { ...row.deviceSource, format: "serato" as const } } : row);
    };
    backend.trackCues = () => Promise.resolve([
      { id: "", letter: "A", memory: false, positionMs: 1000, outMs: 0, colour: "#CC0000", comment: "Drop", activeLoop: false },
      { id: "", letter: "B", memory: false, positionMs: 4000, outMs: 8000, colour: "#27AAE1", comment: "", activeLoop: false },
    ]);
  });
}

test("a Serato crate opens, plays its cues, and takes no edit", async ({ page }, info) => {
  await page.goto("/?writable=1");
  await expect(page.getByTestId("browser-title")).toContainText("Tracks)");
  await addSerato(page);
  await page.getByRole("tablist", { name: "Library sources" }).getByRole("tab", { name: "Devices" }).click();
  await page.getByRole("button", { name: "Expand TEST" }).dispatchEvent("mousedown");
  const tree = page.getByRole("navigation", { name: "Library" });
  await expect(tree.getByRole("treeitem", { name: /Serato$/ })).toBeVisible();
  await tree.getByRole("treeitem", { name: /House$/ }).click();
  await expect(trackRows(page)).toHaveCount(3);

  await trackRows(page).first().locator('[role="gridcell"][data-col="title"]').dblclick();
  await expect(pad(page, "A")).toHaveAttribute("aria-pressed", "true");
  await expect(pad(page, "A")).toBeEnabled();
  await expect(pad(page, "B")).toBeEnabled();
  await expect(pad(page, "C")).toBeDisabled();
  await expect(player(page).getByRole("button", { name: "Set memory cue", exact: true })).toBeDisabled();
  await pad(page, "A").click({ button: "right" });
  await expect(page.getByRole("menu", { name: "Hot cue color" })).toHaveCount(0);
  await page.screenshot({ path: info.outputPath("serato.png") });

  await pad(page, "A").click();
  await expect(player(page).getByRole("button", { name: "Pause", exact: true })).toBeEnabled();
});
