import { expect, test } from "@playwright/test";

for (const forcedColors of ["none", "active"] as const) {
  test(`Reader note entry has a single keyboard outline and stable save feedback (${forcedColors})`, async ({
    page,
  }) => {
    await page.emulateMedia({ forcedColors });
    await page.goto("/tests/browser/fixtures/?view=note-confirmation&save-error");
    const note = page.getByRole("complementary", { name: "Annotation note" });
    const input = note.getByRole("textbox", { name: "Note text" });
    const field = note.locator("label").filter({
      has: page.getByRole("textbox", { name: "Note text" }),
    });
    const status = note.getByRole("status");
    const retry = status.getByRole("button", { name: "Retry" });

    await input.click();
    await expect(field).toHaveCSS("outline-style", "none");
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Tab");
    await expect(input).toBeFocused();
    await expect(input).toHaveCSS("outline-style", "none");
    await expect(field).toHaveCSS("outline-width", "2px");
    await expect(field).toHaveCSS("outline-style", "solid");
    await expect(field).toHaveCSS("outline-offset", "-2px");

    const before = await status.boundingBox();
    expect(before?.height).toBe(28);
    await page.keyboard.press("Tab");
    await expect(retry).toBeFocused();
    await retry.press("Enter");
    await expect(status).toHaveText("Changes save automatically");
    expect(await status.boundingBox()).toEqual(before);
  });
}

for (const key of ["Enter", "Space"]) {
  test(`Reader note confirmation cancels safely on repeated ${key}`, async ({ page }) => {
    await page.goto("/tests/browser/fixtures/?view=note-confirmation");
    const opener = page.getByRole("button", { name: "Delete note", exact: true });
    await opener.focus();
    await opener.press(key);

    const confirmation = page.getByRole("group", { name: "Delete note confirmation" });
    await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
    await page.keyboard.press(key);

    await expect(confirmation).toHaveCount(0);
    await expect(page.getByTestId("mutation-count")).toHaveText("0");
    await expect(opener).toBeFocused();
  });

  test(`Clear progress confirmation cancels safely on repeated ${key}`, async ({ page }) => {
    await page.goto("/tests/browser/fixtures/?view=library-confirmations");
    const opener = page.getByRole("button", { name: "Clear reading progress", exact: true });
    await opener.focus();
    await opener.press(key);

    const confirmation = page.getByRole("dialog", { name: "Clear reading progress?" });
    await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
    await page.keyboard.press(key);

    await expect(confirmation).toHaveCount(0);
    await expect(page.getByTestId("mutation-count")).toHaveText("0");
    const details = page.getByRole("dialog", { name: "Fixture", exact: true });
    await expect(
      details.getByRole("button", { name: "Clear reading progress", exact: true }),
    ).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(details).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "Clear reading progress", exact: true }),
    ).toBeFocused();
  });
}

test("Reader note deletion remains available through deliberate keyboard focus", async ({
  page,
}) => {
  await page.goto("/tests/browser/fixtures/?view=note-confirmation");
  await page.getByRole("button", { name: "Delete note", exact: true }).click();
  const confirmation = page.getByRole("group", { name: "Delete note confirmation" });
  await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(confirmation.getByRole("button", { name: "Delete", exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("mutation-count")).toHaveText("1");
});

test("Clearing progress remains available through deliberate keyboard focus", async ({ page }) => {
  await page.goto("/tests/browser/fixtures/?view=library-confirmations");
  await page.getByRole("button", { name: "Clear reading progress", exact: true }).click();
  const confirmation = page.getByRole("dialog", { name: "Clear reading progress?" });
  await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(
    confirmation.getByRole("button", { name: "Clear progress", exact: true }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("mutation-count")).toHaveText("1");
});

for (const [openerName, title] of [
  ["Delete book", "Delete EPUB file?"],
  ["Delete selected books", "Delete 1 selected books?"],
  ["Delete folder", "Delete “Fixture folder” folder?"],
]) {
  test(`${openerName} preserves its existing safe initial focus`, async ({ page }) => {
    await page.goto("/tests/browser/fixtures/?view=library-confirmations");
    const opener = page.getByRole("button", { name: openerName, exact: true });
    await opener.focus();
    await opener.press("Enter");
    const confirmation = page.getByRole("dialog", { name: title, exact: true });
    await expect(confirmation.getByRole("button", { name: "Cancel" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(confirmation).toHaveCount(0);
    await expect(page.getByTestId("mutation-count")).toHaveText("0");
    await expect(opener).toBeFocused();
  });
}
