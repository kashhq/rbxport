import { expect, test } from "@playwright/test";

test("a playlist offers each stick for rekordbox, for Serato and for both, and Serato never runs the rekordbox export", async ({ page }, info) => {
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
  await expect(page.getByRole("menuitem", { name: "TEST (rekordbox)", exact: true })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: "TEST (rekordbox + Serato)", exact: true })).toBeVisible();
  await page.screenshot({ path: info.outputPath("menu.png") });
  await page.getByRole("menuitem", { name: "TEST (Serato)", exact: true }).click();
  // The browser build has no Serato writer, so the reason is what shows.
  await expect(page.getByText("A Serato export can only be written in the desktop app.")).toBeVisible();
  await expect(page.locator("body")).not.toHaveAttribute("data-rekordbox-export");
});

test("tracks have the same choices, and both warns of the second copy before anything runs", async ({ page }) => {
  await page.goto("/?writable=1");
  await expect(page.getByTestId("browser-title")).toContainText("Tracks)");
  const asked = () => page.evaluate(() => (window as { __confirmed?: unknown }).__confirmed);
  const choose = async (name: string) => {
    await page.locator('[role="row"][aria-selected]').first().click({ button: "right" });
    await page.getByRole("menuitem", { name: /^Export Track/ }).first().hover();
    await page.getByRole("menuitem", { name, exact: true }).click();
  };
  await page.evaluate(() => { (window as { __confirmAnswer?: boolean }).__confirmAnswer = false; });
  await choose("TEST (rekordbox + Serato)");
  await expect(page.getByRole("contentinfo")).toContainText("Export stopped.");
  expect(JSON.stringify(await asked())).toContain("twice the space");

  await page.evaluate(() => { (window as { __confirmAnswer?: boolean }).__confirmAnswer = true; });
  await choose("TEST (rekordbox + Serato)");
  // Serato goes first, and the browser build has no writer for it.
  await expect(page.getByText("A Serato export can only be written in the desktop app.")).toBeVisible();
});
