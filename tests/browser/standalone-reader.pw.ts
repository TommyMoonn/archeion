import { expect, test } from "@playwright/test";

test("temporary Reader opens a publication with navigation and appearance but no persistence", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/standalone-reader.html");
  await expect(page.locator(".epub-container iframe").first()).toBeAttached({ timeout: 15_000 });
  const windowControls = page.getByRole("group", { name: "Window controls" });
  await expect(
    windowControls.getByRole("button", { name: "Maximize or restore window" }),
  ).toBeVisible();
  await expect(windowControls.getByRole("button", { name: "Close window" })).toHaveCSS(
    "height",
    "32px",
  );
  await expect(page.getByRole("button", { name: "Close Reader" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Annotations", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Bookmark", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Find in book" })).toBeVisible();
  const navigation = page.getByRole("button", { name: "Book navigation" });
  await navigation.focus();
  await expect(navigation).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("complementary", { name: "Book navigation" })).toBeVisible();
  await expect(page.getByRole("button", { name: /continuation/i }).first()).toBeVisible();
  await page.getByRole("button", { name: "Close book navigation" }).click();
  await page.getByRole("button", { name: "Find in book" }).click();
  await page.getByRole("searchbox", { name: "Find text in book" }).fill("Fixture");
  await expect(page.getByRole("list", { name: "Search results" })).toBeVisible();
  await page.getByRole("button", { name: "Close find in book" }).click();
  await page.getByRole("button", { name: "Reader settings" }).click();
  await expect(page.getByRole("radiogroup", { name: "Book layout" })).toBeVisible();
});

test("narrow standalone toolbar keeps Close and the visibility toggle usable at scaled text", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 700 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/tests/browser/fixtures/standalone-reader.html");

  const toolbar = page.locator("#reader-toolbar");
  const stage = page.locator("[data-reader-stage]");
  const close = toolbar.getByRole("button", { name: "Close Reader", exact: true });
  const toggle = page.getByRole("button", { name: "Hide Reader toolbar", exact: true });
  await expect(toolbar.getByText(/Book \d/)).toHaveCSS("font-variant-numeric", "tabular-nums");
  await page.locator("html").evaluate((root) => {
    root.style.fontSize = "150%";
  });
  await expect(close).toHaveCSS("width", "36px");
  await expect(close).toHaveCSS("height", "36px");
  await expect(close).toHaveCSS("cursor", "pointer");
  await expect(close.getByText("Close", { exact: true })).toBeHidden();
  await expect(toggle).toHaveCSS("width", "32px");
  await expect
    .poll(async () => {
      const header = (await toolbar.boundingBox())!;
      return (await stage.boundingBox())!.y - (header.y + header.height);
    })
    .toBe(0);

  const chapter = toolbar.locator("[aria-live=polite]");
  const nextChapter = toolbar.getByRole("button", { name: "Next chapter", exact: true });
  const firstChapterTitle = await chapter.textContent();
  const closeBounds = await close.boundingBox();
  const toggleBounds = await toggle.boundingBox();
  await nextChapter.click();
  await expect(chapter).not.toHaveText(firstChapterTitle ?? "");
  expect(await close.boundingBox()).toEqual(closeBounds);
  expect(await toggle.boundingBox()).toEqual(toggleBounds);

  await page.keyboard.press("Tab");
  await toggle.focus();
  await expect(toggle).toHaveCSS("outline-width", "2px");
  await toggle.press("Enter");
  const collapsed = page.getByRole("button", { name: "Show Reader toolbar", exact: true });
  await expect(collapsed).toBeFocused();
  await expect(page.locator("[data-reader-controls]")).toHaveAttribute("inert", "");
  await expect(close).toHaveCount(0);
  await collapsed.press("Enter");
  await expect(toggle).toBeFocused();
  await expect(close).toBeVisible();
  await close.click();
  await expect(page.locator("html")).toHaveAttribute("data-closed-reader", "true");
});

test("Reader toolbar uses system button colors on hover and on the expanded toggle", async ({
  page,
}) => {
  await page.emulateMedia({
    forcedColors: "active",
    colorScheme: "light",
    reducedMotion: "reduce",
  });
  await page.goto("/tests/browser/fixtures/standalone-reader.html");
  const toggle = page.getByRole("button", { name: "Hide Reader toolbar", exact: true });
  const navigation = page.getByRole("button", { name: "Book navigation", exact: true });

  const colors = await page.evaluate(() => {
    const probe = document.createElement("button");
    document.body.append(probe);
    const systemColor = (value: string) => {
      probe.style.color = value;
      return getComputedStyle(probe).color;
    };
    const resolved = {
      button: systemColor("ButtonText"),
      highlight: systemColor("Highlight"),
      link: systemColor("LinkText"),
    };
    probe.remove();
    return resolved;
  });
  await expect(toggle).toHaveCSS("border-top-color", colors.button);
  await toggle.hover();
  await expect(toggle).toHaveCSS("color", colors.button);
  await expect(toggle).toHaveCSS("border-top-color", colors.highlight);
  await navigation.hover();
  await expect(navigation).toHaveCSS("color", colors.button);
  const close = page.getByRole("button", { name: "Close Reader", exact: true });
  await close.hover();
  await expect(close).toHaveCSS("color", colors.link);
});

test("malformed external publication stays in the Reader and can be closed", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/standalone-reader.html?malformed");
  const recovery = page.getByRole("main").getByRole("alert");
  await expect(recovery.getByRole("heading", { name: "EPUB could not be opened" })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByRole("button", { name: "Close Reader", exact: true })).toBeVisible();
  await recovery.getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.locator("html")).toHaveAttribute("data-closed-reader", "true");
});

test("missing launch request keeps recovery in the standalone window content", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/standalone-reader.html?missing-request");
  const main = page.getByRole("main");
  await expect(
    main.getByRole("heading", { name: "Unable to read the launch request" }),
  ).toBeVisible();
  await expect(main.getByRole("alert")).toHaveText(
    "Close Archeion and try opening the EPUB again.",
  );
  const content = page.locator("[data-window-frame-content]");
  await expect.poll(() => main.boundingBox()).toEqual(await content.boundingBox());
  await expect(page.getByRole("button", { name: "Close window", exact: true })).toBeVisible();
});

test("temporary Reader opens Quick Actions from the keyboard and restores toolbar focus", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/standalone-reader.html");
  const opener = page.getByRole("button", { name: "Book navigation", exact: true });
  await expect(opener).toBeVisible({ timeout: 15_000 });
  await opener.focus();
  await page.keyboard.press("Control+Shift+P");

  const dialog = page.getByRole("dialog", { name: "Quick Actions" });
  const search = dialog.getByRole("combobox", { name: "Search Quick Actions" });
  await expect(search).toBeFocused();
  await search.fill("book navigation");
  await expect(dialog.getByRole("option", { name: /Reader:.*navigation/i })).toBeVisible();
  await search.press("Escape");
  await expect(dialog).not.toBeVisible();
  await expect(opener).toBeFocused();
});
