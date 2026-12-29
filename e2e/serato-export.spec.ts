import { expect, test } from "@playwright/test";

test("a playlist offers each stick for rekordbox and for Serato, and Serato never runs the rekordbox export", async ({ page }, info) => {
  await page.goto("/?writable=1");
  await expect(page.getByTestId("browser-title")).toContainText("Tracks)");
  await page.evaluate(async () => {
    const moduleUrl = performance.getEntriesByType("resource").map((entry) => entry.name).find((url) => url.includes("/src/ipc/client.ts"));
    if (!moduleUrl) throw new Error("The active backend module was not loaded.");
    const { getBackend } = await import(/* @vite-ignore */ moduleUrl) as typeof import("../src/ipc/client");
    const backend = await getBackend();
    backend.exportPlaylist = () => { document.body.dataset["rekordboxExport"] = "ran"; return Promise.reject(new Error("rekordbox export")); };
  });
  const tree = page.getByRole("navigation", { name: "Library" });
  await tree.locator('[role="treeitem"][data-kind="playlist"]').first().click({ button: "right" });
  await page.getByRole("menuitem", { name: /^Export Playlist/ }).first().hover();
  await expect(page.getByRole("menuitem", { name: "TEST", exact: true })).toBeVisible();
  await page.screenshot({ path: info.outputPath("menu.png") });
  await page.getByRole("menuitem", { name: "TEST (Serato)", exact: true }).click();
  // The browser build has no Serato writer, so the reason is what shows.
  await expect(page.getByText("A Serato export can only be written in the desktop app.")).toBeVisible();
  await expect(page.locator("body")).not.toHaveAttribute("data-rekordbox-export");
});
