import { expect, test, type Page } from "@playwright/test";
import { MAIN_CONTENT_ID } from "../../src/components/SkipLink";
import lightManifest from "../../themes/built-in/archeion-light/theme.json" with { type: "json" };
import { themeColorContrastRatio } from "../../src/themes/themeColor";
import type { ThemeColor } from "../../src/themes/themeTokenRegistry";

for (const motion of ["off", "on"]) {
  for (const origin of ["page", "control"]) {
    test(`theme confirmation restores ${origin} focus with motion ${motion}`, async ({ page }) => {
      await page.goto(`/tests/browser/fixtures/ui-stability.html?count=2&motion=${motion}`);
      const { main, opener } = await waitForLibrary(page);
      if (origin === "page") await main.click({ position: { x: 10, y: 10 } });
      else await opener.focus();
      await page.keyboard.press("Control+Shift+P");
      const search = page.getByRole("dialog", { name: "Quick Actions" }).getByRole("combobox");
      await search.fill("Change theme");
      await search.press("Enter");
      await expect(search).toHaveAttribute("placeholder", "Change theme…");
      await search.fill("Light");
      await search.press("Enter");
      await expect(search).not.toBeVisible();
      await expect(main).not.toBeFocused();
      await expect(main).toHaveCSS("outline-style", "none");
      if (origin === "control") await expect(opener).toBeFocused();
      await expect
        .poll(async () =>
          toHex(await main.evaluate((element) => getComputedStyle(element).backgroundColor)),
        )
        .toBe(lightManifest.app.main.toLowerCase());
    });
  }
}

test("short Quick Actions window keeps navigation within the results and resets on reopen", async ({
  page,
}) => {
  await page.setViewportSize({ width: 500, height: 520 });
  await page.goto("/tests/browser/fixtures/ui-stability.html?count=2&motion=off");
  await expect(page.getByRole("heading", { name: "Library", exact: true })).toBeVisible({
    timeout: 15_000,
  });
  await page.keyboard.press("Control+Shift+P");
  const dialog = page.getByRole("dialog", { name: "Quick Actions" });
  const search = dialog.getByRole("combobox");
  const results = dialog.locator("[data-quick-actions-results]");
  const commands = dialog.getByRole("listbox", { name: "Available commands" });
  await expect(search).toBeFocused();
  await expect(dialog).toHaveCSS("width", "476px");
  await expect(dialog).toHaveCSS("height", "486px");
  await expect(dialog).toHaveCSS("margin-top", "16px");

  await search.press("End");
  const selected = commands.getByRole("option", { selected: true });
  await expect(selected).toBeInViewport();
  await expect
    .poll(() =>
      results.evaluate((list) => {
        const active = list.querySelector('[role="option"][aria-selected="true"]');
        if (!active) return false;
        const panel = list.getBoundingClientRect();
        const row = active.getBoundingClientRect();
        return list.scrollTop > 0 && row.top >= panel.top && row.bottom <= panel.bottom;
      }),
    )
    .toBe(true);
  await expect(search).toBeFocused();

  await search.fill("no matching action");
  await expect(dialog.getByRole("status")).toContainText("No matching commands");
  await expect(search).not.toHaveAttribute("aria-activedescendant");
  await search.press("Escape");
  await expect(dialog).not.toBeVisible();
  await page.keyboard.press("Control+Shift+P");
  await expect(search).toBeFocused();
  await expect(search).toHaveValue("");
  await expect(commands.getByRole("option").first()).toHaveAttribute("aria-selected", "true");
});

test("keyboard selection keeps a full-row indicator and restores the root after a child mode", async ({
  page,
}) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto("/tests/browser/fixtures/ui-stability.html?count=2&motion=off");
  await waitForLibrary(page);
  await page.keyboard.press("Control+Shift+P");
  const dialog = page.getByRole("dialog", { name: "Quick Actions" });
  const search = dialog.getByRole("combobox");
  await search.fill("Change theme");
  await search.press("Enter");

  const mode = dialog.getByRole("listbox", { name: "Change theme", exact: true });
  const selected = mode.getByRole("option", { selected: true });
  const initial = await selected.getAttribute("id");
  await search.press("ArrowDown");
  await expect(selected).not.toHaveAttribute("id", initial ?? "");
  await expect(selected).toHaveCSS("outline-style", "solid");
  await expect(selected).toHaveCSS("outline-width", "1px");
  await expect(selected).toHaveCSS("outline-offset", "-1px");
  await expect(search).toBeFocused();

  await search.press("Escape");
  await expect(search).toBeFocused();
  await expect(search).toHaveValue("Change theme");
  await expect(dialog.getByRole("option", { name: /Change theme/, selected: true })).toBeVisible();
});

test("Quick Actions theme save failure retains a readable alert in forced colors", async ({
  page,
}) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto(
    "/tests/browser/fixtures/ui-stability.html?count=2&theme=dark&motion=off&settingsSaveFailure",
  );
  await waitForLibrary(page);
  await page.keyboard.press("Control+Shift+P");
  const dialog = page.getByRole("dialog", { name: "Quick Actions" });
  const search = dialog.getByRole("combobox");
  await search.fill("Change theme");
  await search.press("Enter");
  await search.fill("Light");
  await search.press("Enter");

  const feedback = dialog.getByRole("alert");
  await expect(feedback).toContainText(/could not be saved/i);
  await expect(feedback).toHaveCSS(
    "background-color",
    await dialog.evaluate((element) => getComputedStyle(element).backgroundColor),
  );
  await expect(search).toBeFocused();
});

for (const theme of ["dark", "light", "custom", "forced-colors"]) {
  test(`Skip to content uses themed keyboard focus in ${theme}`, async ({ page }) => {
    if (theme === "forced-colors") await page.emulateMedia({ forcedColors: "active" });
    await page.goto(
      `/tests/browser/fixtures/ui-stability.html?count=2&motion=off&theme=${theme === "forced-colors" ? "light" : theme}`,
    );
    const { main } = await waitForLibrary(page);
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(main).toBeFocused();
    await expect(main).toHaveCSS("outline-style", "solid");
    await expect(main).toHaveCSS("outline-width", "2px");
    const colors = await main.evaluate((element, forced) => {
      const probe = document.createElement("span");
      probe.style.color = forced ? "Highlight" : "var(--focus)";
      element.append(probe);
      const expected = getComputedStyle(probe).color;
      probe.remove();
      const style = getComputedStyle(element);
      return { ring: style.outlineColor, background: style.backgroundColor, expected };
    }, theme === "forced-colors");
    expect(colors.ring).toBe(colors.expected);
    expect(
      themeColorContrastRatio(
        toHex(colors.ring),
        toHex(colors.background),
        toHex(colors.background),
        theme === "light" || theme === "forced-colors" ? "light" : "dark",
      ),
    ).toBeGreaterThanOrEqual(3);
  });
}

async function waitForLibrary(page: Page) {
  const opener = page.getByRole("button", { name: "Collapse sidebar", exact: true });
  // A cold Vite fixture must finish booting before the focus interaction starts.
  await expect(opener).toBeVisible({ timeout: 15_000 });
  const main = page.locator(`#${MAIN_CONTENT_ID}`);
  await expect(main).toBeVisible();
  return { main, opener };
}

function toHex(rgb: string): ThemeColor {
  const channels = rgb.match(/[\d.]+/g)?.map(Number);
  if (!channels || (channels.length !== 3 && channels.length !== 4))
    throw new Error(`Expected RGB or RGBA: ${rgb}`);
  const bytes = channels.slice(0, 3);
  if (channels.length === 4) bytes.push(Math.round(channels[3] * 255));
  return `#${bytes.map((value) => value.toString(16).padStart(2, "0")).join("")}`;
}
