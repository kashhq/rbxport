/**
 * LIBRARY | PERFORM (fork, src/perform/performMode.ts): a trip to the library
 * mid-set changes what is drawn and nothing that is heard.
 */
import { expect, test, type Locator, type Page } from "@playwright/test";

const deck = (page: Page, b = false) => page.getByRole("region", { name: b ? "Preview player B" : "Preview player", exact: true });
const transport = (page: Page, b = false) => page.getByRole("group", { name: b ? "Deck B transport" : "Deck A transport" });
const mode = (page: Page, name: "LIBRARY" | "PERFORM") => page.getByRole("button", { name, exact: true });
const crossfader = (page: Page) => page.getByRole("slider", { name: "Crossfader", includeHidden: true });

async function elapsed(player: Locator) {
  const text = await player.locator('[class*="elapsed"]').textContent();
  const [, minutes, seconds] = /(\d+):(\d+(?:\.\d)?)/.exec(text ?? "") ?? [];
  return Number(minutes) * 60 + Number(seconds);
}

async function layout(page: Page, name: string) {
  await page.getByRole("button", { name: "Layout", exact: true }).click();
  await page.getByRole("menuitemradio", { name, exact: true }).click();
}

async function open(page: Page) {
  await page.goto("/");
  await expect(page.getByTestId("browser-title")).toContainText("Tracks)");
}

/** PERFORM with both decks playing and the crossfader off centre. */
async function playSet(page: Page) {
  await mode(page, "PERFORM").click();
  await page.locator('[role="gridcell"][data-col="title"]').nth(0).dblclick();
  await page.locator('[role="gridcell"][data-col="title"]').nth(1).click({ button: "right" });
  const menu = page.getByRole("menu", { name: "Track" });
  await menu.getByRole("menuitem", { name: "Load", exact: true }).hover();
  await menu.getByRole("menuitem", { name: "Load track to player 2" }).click();
  await expect(deck(page, true).getByTestId("player-title")).not.toHaveText("");
  await transport(page).getByRole("button", { name: "Play", exact: true }).click();
  await transport(page, true).getByRole("button", { name: "Play", exact: true }).click();
  await crossfader(page).press("ArrowUp");
  await expect(crossfader(page)).toHaveAttribute("aria-valuenow", "0.45");
  await expect.poll(() => elapsed(deck(page))).toBeGreaterThan(0.5);
  await expect.poll(() => elapsed(deck(page, true))).toBeGreaterThan(0.5);
}

async function stillPlaying(page: Page) {
  await expect(mode(page, "PERFORM")).toHaveAttribute("aria-pressed", "true");
  await expect(crossfader(page)).toHaveAttribute("aria-valuenow", "0.45");
  for (const b of [false, true]) {
    await expect(transport(page, b).getByRole("button", { name: "Pause", exact: true })).toBeVisible();
    const seen = await elapsed(deck(page, b));
    await expect.poll(() => elapsed(deck(page, b))).toBeGreaterThan(seen);
  }
}

for (const name of ["1 PLAYER", "SIMPLE PLAYER", "FULL BROWSER"]) {
  test(`the set plays on through a library in ${name}`, async ({ page }) => {
    await open(page);
    await layout(page, name);
    await playSet(page);
    const before = await elapsed(deck(page, true));

    await mode(page, "LIBRARY").click();
    await expect(deck(page, true)).toBeHidden();
    await expect(crossfader(page)).toBeHidden();
    if (name === "FULL BROWSER") await expect(deck(page)).toBeHidden();
    else await expect(deck(page)).toBeVisible();
    await page.waitForTimeout(1_000);

    await mode(page, "PERFORM").click();
    expect(await elapsed(deck(page, true))).toBeGreaterThan(before + 0.9);
    await stillPlaying(page);
    // Drawn again after being hidden, not left at no size.
    const canvas = await deck(page, true).locator("canvas").first().boundingBox();
    expect(canvas?.width ?? 0).toBeGreaterThan(200);
  });
}

test("a layout picked in PERFORM goes to the library without stopping the set", async ({ page }) => {
  await open(page);
  await playSet(page);
  await layout(page, "FULL BROWSER");
  await expect(mode(page, "LIBRARY")).toHaveAttribute("aria-pressed", "true");
  await expect(deck(page)).toBeHidden();
  await page.keyboard.press("ControlOrMeta+e");
  await stillPlaying(page);
});

test("the panels close for PERFORM and come back with LIBRARY, across a restart", async ({ page }) => {
  await open(page);
  const body = page.getByTestId("body");
  await page.keyboard.press("ControlOrMeta+i");
  if ((await body.getAttribute("data-info")) === null) await page.getByRole("button", { name: /^Information/ }).first().click();
  await expect(body).toHaveAttribute("data-info", "");

  await page.keyboard.press("ControlOrMeta+e");
  await expect(mode(page, "PERFORM")).toHaveAttribute("aria-pressed", "true");
  await expect(body).not.toHaveAttribute("data-info");
  await expect(deck(page, true)).toBeVisible();

  await page.reload();
  await expect(page.getByTestId("browser-title")).toContainText("Tracks)");
  await expect(mode(page, "PERFORM")).toHaveAttribute("aria-pressed", "true");
  await mode(page, "LIBRARY").click();
  await expect(body).toHaveAttribute("data-info", "");
  await expect(deck(page, true)).toBeHidden();
});
