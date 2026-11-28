import { expect, test } from "@playwright/test";
import { waitForLibraryFixture } from "./ui-stability-readiness";

const fixture = "/tests/browser/fixtures/ui-stability.html";

for (const view of ["grid", "list"] as const) {
  test(`${view} retains a matching card and cover resource`, async ({ page }) => {
    await page.addInitScript(() => {
      const revoke = URL.revokeObjectURL.bind(URL);
      URL.revokeObjectURL = (url) => {
        document.documentElement.dataset.revokedCoverUrls = `${document.documentElement.dataset.revokedCoverUrls ?? ""}\n${url}`;
        revoke(url);
      };
    });
    await page.goto(`${fixture}?count=2`, { waitUntil: "domcontentloaded" });
    await waitForLibraryFixture(page);
    await expect(page.locator(".book-grid")).toBeVisible();
    await page.evaluate((view) => window.uiStabilityFixture.setView(view), view);
    const card = page.locator("[data-reader-book-id]").first();
    const image = card.locator("img");
    await expect
      .poll(() => image.evaluate((node) => (node as HTMLImageElement).naturalWidth))
      .toBe(120);
    const identity = await card.elementHandle();
    const url = await image.getAttribute("src");
    await page.getByRole("searchbox", { name: "Search library" }).fill("Book-0000");
    await expect(page.locator("[data-window-total]")).toHaveAttribute("data-window-total", "1");
    expect(
      await identity!.evaluate((node) => node === document.querySelector("[data-reader-book-id]")),
    ).toBe(true);
    expect(await image.getAttribute("src")).toBe(url);
    await page.getByRole("button", { name: "Select books", exact: true }).click();
    expect(await identity!.evaluate((node) => node.isConnected)).toBe(true);
    expect(
      (await page.locator("html").getAttribute("data-revoked-cover-urls")) ?? "",
    ).not.toContain(url);
  });
}

test("populated Library grid and list fill the same width as their toolbar", async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto(`${fixture}?count=50&motion=off`, { waitUntil: "domcontentloaded" });
  await waitForLibraryFixture(page);
  await expect(page.locator(".book-grid")).toHaveAttribute("data-window-total", "50");
  await expect(page.locator(".library-result-count")).toHaveCSS(
    "font-variant-numeric",
    "tabular-nums",
  );

  for (const label of ["Create folder", "About Archeion", "Settings"]) {
    await expect(page.getByRole("button", { name: label, exact: true })).toHaveCSS(
      "cursor",
      "pointer",
    );
  }
  await expect(page.locator(".book-favorite").first()).toHaveCSS("cursor", "pointer");

  for (const view of ["grid", "list"] as const) {
    await page.evaluate((nextView) => window.uiStabilityFixture.setView(nextView), view);
    const collection = page.locator(view === "grid" ? ".book-grid" : ".book-list");
    await expect(collection).toHaveAttribute("data-window-total", "50");
    for (const viewport of [
      { width: 1920, height: 1080 },
      { width: 1920, height: 640 },
      { width: 1280, height: 800 },
    ]) {
      await page.setViewportSize(viewport);
      const sort = page.getByRole("combobox", { name: "Sort library" });
      await expect
        .poll(async () => (await sort.boundingBox())?.width ?? 0)
        .toBeGreaterThanOrEqual(177);
      for (const label of ["Select books", "Rescan archive"]) {
        const icon = page.getByRole("button", { name: label, exact: true }).locator(".icon-slot");
        await expect(icon).toHaveCSS("width", "18px");
        await expect(icon).toHaveCSS("height", "18px");
      }
      await expect
        .poll(() =>
          collection.evaluate((node) => {
            const toolbar = document.querySelector(".library-header")!.getBoundingClientRect();
            const results = node.getBoundingClientRect();
            return Math.max(
              Math.abs(results.left - toolbar.left),
              Math.abs(results.right - toolbar.right),
            );
          }),
        )
        .toBeLessThan(1);
    }
  }
});

test("list columns retain their fixed spacing and use all available identity width", async ({
  page,
}) => {
  await page.goto(`${fixture}?count=50&motion=off&longBookMetadata`);
  await waitForLibraryFixture(page);
  await expect(page.locator(".book-grid")).toBeVisible();
  await page.evaluate(() => {
    window.uiStabilityFixture.setView("list");
    document.documentElement.style.fontSize = "24px";
  });
  const row = page.locator(".book-row").first();
  const primary = row.locator(".book-row__select");
  for (const width of [1280, 1100, 821, 820, 560]) {
    await page.setViewportSize({ width, height: 800 });
    await expect
      .poll(() =>
        primary.evaluate((button) => {
          const style = getComputedStyle(button);
          return {
            columns: style.gridTemplateColumns.split(" ").length,
            gap: style.columnGap,
            start: style.paddingInlineStart,
            end: style.paddingInlineEnd,
          };
        }),
      )
      .toEqual({
        columns: width > 1100 ? 4 : width > 820 ? 3 : 2,
        gap: "16px",
        start: "10px",
        end: "124px",
      });
    if (width > 1100) await expect(row.locator(".book-row__file")).toBeVisible();
    else await expect(row.locator(".book-row__file")).toBeHidden();
    if (width > 820) await expect(row.locator(".book-row__date")).toBeVisible();
    else await expect(row.locator(".book-row__date")).toBeHidden();
    await expect(row.locator(".book-cover")).toHaveCSS("width", "42px");
  }
});

test("bulk action menu preserves selection and hands focus back from the metadata dialog", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${fixture}?count=2&motion=off`);
  await waitForLibraryFixture(page);
  await expect(page.locator(".book-grid")).toBeVisible();
  await page.evaluate(() => window.uiStabilityFixture.setView("list"));
  await page.getByRole("button", { name: "Select books", exact: true }).click();
  await page.getByRole("button", { name: "Select all", exact: true }).click();
  const bar = page.getByRole("group", { name: "Book selection actions" });
  const statusIcon = bar.locator(".library-selection-bar__status-icon");
  await expect(statusIcon).toHaveCSS("width", "20px");
  await expect(statusIcon).toHaveCSS("height", "20px");
  const trigger = bar.getByRole("button", { name: "More bulk actions" });
  const menu = page.getByRole("menu", { name: "More bulk actions" });
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Edit metadata" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(trigger).toBeFocused();
  await expect(bar).toContainText("2 selected");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Edit metadata for 2 books" });
  await expect(dialog).toBeVisible();
  await expect(menu).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(trigger).toBeFocused();
  await expect(bar).toContainText("2 selected");

  await trigger.press("ArrowDown");
  await menu.getByRole("menuitem", { name: "Edit metadata" }).press("Enter");
  await dialog.getByRole("checkbox", { name: "Series" }).press("Space");
  await dialog.getByRole("textbox", { name: "New series" }).fill("Shared series");
  await dialog.getByRole("button", { name: "Review changes" }).press("Enter");
  const review = page.getByRole("dialog", { name: "Review metadata changes" });
  await expect(review).toContainText("2 of 2 selected books will be modified.");
  const back = review.getByRole("button", { name: "Back", exact: true });
  await back.focus();
  await page.keyboard.press("Escape");
  const discard = page.getByRole("dialog", { name: "Discard metadata changes?" });
  await expect(discard.getByRole("button", { name: "Keep editing" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(discard).toHaveCount(0);
  await expect(back).toBeFocused();
  await back.press("Enter");
  await expect(dialog.getByRole("textbox", { name: "New series" })).toHaveValue("Shared series");
  await dialog.getByRole("button", { name: "Cancel", exact: true }).press("Enter");
  await discard.getByRole("button", { name: "Discard changes" }).press("Enter");
  await expect(dialog).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect(bar).toContainText("2 selected");

  await trigger.click();
  await expect(menu).toBeVisible();
  await page.getByRole("combobox", { name: "Sort library" }).click();
  await expect(menu).toBeHidden();
  await expect(bar).toContainText("2 selected");
});

test("cancelling bulk file dialogs returns focus and preserves the selected books", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${fixture}?count=2&motion=off`, { waitUntil: "domcontentloaded" });
  await waitForLibraryFixture(page);
  await expect(page.locator(".book-grid")).toBeVisible();
  await page.getByRole("button", { name: "Select books", exact: true }).click();
  const bar = page.getByRole("group", { name: "Book selection actions" });
  const moveTrigger = bar.getByRole("button", { name: "Move selected books", exact: true });
  await expect(moveTrigger).toBeDisabled();
  await bar.getByRole("button", { name: "Select all", exact: true }).click();

  await moveTrigger.press("Enter");
  const move = page.getByRole("dialog", { name: "Move 2 selected books", exact: true });
  await expect(move.getByRole("button", { name: "Move", exact: true })).toBeEnabled();
  await expect(move.getByRole("heading", { name: "Move 2 selected books" })).toBeFocused();
  await expect(move.getByRole("combobox", { name: "Destination" })).toBeEnabled();
  await page.keyboard.press("Escape");
  await expect(move).toHaveCount(0);
  await expect(moveTrigger).toBeFocused();
  await expect(bar).toContainText("2 selected");

  const more = bar.getByRole("button", { name: "More bulk actions" });
  await more.press("ArrowDown");
  const menu = page.getByRole("menu", { name: "More bulk actions" });
  await menu.getByRole("menuitem", { name: "Delete to Recycle Bin" }).press("Enter");
  const deletion = page.getByRole("dialog", { name: "Delete 2 selected books?", exact: true });
  await expect(deletion.getByRole("button", { name: "Cancel", exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(deletion).toHaveCount(0);
  await expect(more).toBeFocused();
  await expect(bar).toContainText("2 selected");
});

for (const width of [1280, 900]) {
  test(`selection header morphs without moving the collection at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto(`${fixture}?count=2`, { waitUntil: "domcontentloaded" });
    await waitForLibraryFixture(page);

    const header = page.locator(".library-header");
    const collection = page.locator(".library-content--books");
    await expect(collection).toHaveAttribute("data-surface-state", "results");
    await expect(page.locator(".book-grid")).toBeVisible();

    await collection.evaluate(async (element) => {
      await Promise.all(element.getAnimations().map((animation) => animation.finished));
    });
    const initialGeometry = await page.evaluate(() => {
      const collection = document.querySelector(".library-content--books")!;
      const primaryRow = document.querySelector(".library-header__primary-row")!;
      const controls = document.querySelector(".library-header__control-group")!;
      const primaryRowRect = primaryRow.getBoundingClientRect();
      return {
        collectionTop: collection.getBoundingClientRect().top,
        controlsTop: controls.getBoundingClientRect().top,
        primaryRowTop: primaryRowRect.top,
        primaryRowHeight: primaryRowRect.height,
      };
    });
    await page.getByRole("button", { name: "Select books", exact: true }).click();

    await expect(header).toHaveAttribute("data-selection-mode", "true");
    const selectionBar = header.locator(
      ".library-header__primary-row .library-header__selection-row .library-selection-bar",
    );
    await expect(selectionBar).toBeVisible();
    expect(
      await header
        .locator(".library-header__selection-row")
        .evaluate((node) => node.parentElement?.classList.contains("library-header__primary-row")),
    ).toBe(true);
    await expect(header.locator(".library-header__title")).toHaveAttribute("aria-hidden", "true");
    await expect(header.locator(".library-header__actions")).toHaveAttribute("aria-hidden", "true");
    await expect(header.locator(".library-header__control-group")).not.toHaveAttribute(
      "aria-hidden",
    );
    await expect(header.locator(".library-controls__filters")).toBeVisible();
    await expect(header.locator(".library-controls__display")).toBeVisible();
    await expect(header.getByRole("combobox", { name: "Sort library" })).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(() => {
          const primaryRow = document.querySelector(".library-header__primary-row")!;
          const primaryRowRect = primaryRow.getBoundingClientRect();
          return {
            collectionTop: document
              .querySelector(".library-content--books")!
              .getBoundingClientRect().top,
            controlsTop: document
              .querySelector(".library-header__control-group")!
              .getBoundingClientRect().top,
            primaryRowTop: primaryRowRect.top,
            primaryRowHeight: primaryRowRect.height,
          };
        }),
      )
      .toEqual(initialGeometry);

    const [primaryRowBox, selectionBarBox] = await Promise.all([
      header.locator(".library-header__primary-row").boundingBox(),
      selectionBar.boundingBox(),
    ]);
    expect(primaryRowBox).not.toBeNull();
    expect(selectionBarBox).not.toBeNull();
    expect(selectionBarBox!.y).toBeGreaterThanOrEqual(primaryRowBox!.y - 1);
    expect(selectionBarBox!.y + selectionBarBox!.height).toBeLessThanOrEqual(
      primaryRowBox!.y + primaryRowBox!.height + 1,
    );

    await page.getByRole("button", { name: "Done", exact: true }).click();
    await expect(header).not.toHaveAttribute("data-selection-mode", "true");
    await expect
      .poll(() =>
        page.evaluate(() => {
          const primaryRow = document.querySelector(".library-header__primary-row")!;
          const primaryRowRect = primaryRow.getBoundingClientRect();
          return {
            collectionTop: document
              .querySelector(".library-content--books")!
              .getBoundingClientRect().top,
            controlsTop: document
              .querySelector(".library-header__control-group")!
              .getBoundingClientRect().top,
            primaryRowTop: primaryRowRect.top,
            primaryRowHeight: primaryRowRect.height,
          };
        }),
      )
      .toEqual(initialGeometry);
  });
}

test("keeps Library empty states static while preserving result entrance motion", async ({
  page,
}) => {
  await page.addInitScript(() => {
    document.addEventListener("animationstart", (event) => {
      if (
        event.animationName === "app-motion-view-content-in" &&
        (event.target as Element).classList.contains("library-content--books")
      ) {
        document.documentElement.dataset.collectionEntrances = String(
          Number(document.documentElement.dataset.collectionEntrances ?? 0) + 1,
        );
      }
    });
  });

  await page.goto(`${fixture}?count=0`, { waitUntil: "domcontentloaded" });
  await waitForLibraryFixture(page);
  const root = page.locator(".library-content--books");
  await expect(root).toHaveAttribute("data-surface-state", "empty");
  await expect(root.locator(".empty-state")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-motion", "on");
  expect(await root.evaluate((node) => getComputedStyle(node).animationName)).toBe("none");
  expect(await page.locator("html").getAttribute("data-collection-entrances")).toBeNull();

  await page.evaluate(() => window.uiStabilityFixture.resizeCatalog(2));
  await expect(root).toHaveAttribute("data-surface-state", "results");
  await expect(page.locator(".book-grid")).toBeVisible();
  await expect.poll(() => page.locator("html").getAttribute("data-collection-entrances")).toBe("1");
  expect(await root.evaluate((node) => getComputedStyle(node).animationName)).toBe(
    "app-motion-view-content-in",
  );

  await page.evaluate(() => window.uiStabilityFixture.resizeCatalog(0));
  await expect(root).toHaveAttribute("data-surface-state", "empty");
  await expect(root.locator(".empty-state")).toBeVisible();
  expect(await root.evaluate((node) => getComputedStyle(node).animationName)).toBe("none");
  expect(await page.locator("html").getAttribute("data-collection-entrances")).toBe("1");
});

test("archive, view and Reader handoffs retire ownership with one entrance", async ({ page }) => {
  await page.addInitScript(() => {
    document.addEventListener("animationstart", (event) => {
      if (
        event.animationName === "app-motion-view-content-in" &&
        (event.target as Element).classList.contains("library-content--books")
      ) {
        document.documentElement.dataset.collectionEntrances = String(
          Number(document.documentElement.dataset.collectionEntrances ?? 0) + 1,
        );
      }
    });
  });
  await page.goto(`${fixture}?count=2`, { waitUntil: "domcontentloaded" });
  await waitForLibraryFixture(page);
  const root = page.locator(".library-content--books");
  await expect(root).toHaveAttribute("data-surface-state", "results");
  await expect(page.locator("html")).toHaveAttribute("data-collection-entrances", "1");
  const oldRoot = await root.elementHandle();
  const oldBook = await page.locator("[data-reader-book-id]").first().elementHandle();
  await page.evaluate(() => window.uiStabilityFixture.switchArchive("b"));
  await expect.poll(() => page.evaluate(() => window.uiStabilityState?.().archive)).toBe("b");
  await expect(root).toHaveAttribute("data-surface-state", "results");
  expect(await oldRoot!.evaluate((node) => node.isConnected)).toBe(false);
  expect(await oldBook!.evaluate((node) => node.isConnected)).toBe(false);
  await expect(page.locator("html")).toHaveAttribute("data-collection-entrances", "2");
  await page.evaluate(() => window.uiStabilityFixture.setView("list"));
  await expect(page.locator(".book-list")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-collection-entrances", "3");
  await page.locator(".book-row__select").first().click();
  await page.getByRole("button", { name: "Read book", exact: true }).click();
  await expect(page.locator(".epub-container iframe").first()).toBeVisible();
  await page.getByRole("button", { name: /Back to Library/ }).click();
  await expect(page.locator(".book-list")).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-collection-entrances", "4");
});

for (const view of ["grid", "list"] as const) {
  for (const height of [560, 960]) {
    for (const textScale of [1, 1.25]) {
      test(`${view} collection ownership at ${height}px and ${textScale} text`, async ({
        page,
      }, info) => {
        await page.setViewportSize({ width: 1100, height });
        await page.goto(`${fixture}?count=50`, { waitUntil: "domcontentloaded" });
        await waitForLibraryFixture(page);
        await expect(page.locator(".book-grid")).toBeVisible();
        await page.evaluate((scale) => {
          document.documentElement.style.fontSize = `${16 * scale}px`;
        }, textScale);
        await page.evaluate((view) => window.uiStabilityFixture.setView(view), view);
        const root = page.locator(".library-content--books");
        await expect(root).toHaveAttribute("data-surface-state", "results");
        // Wait for the deliberate entrance to settle before measuring geometry.
        await root.evaluate(async (node) => {
          await Promise.all(node.getAnimations().map((animation) => animation.finished));
        });
        const observation = await root.evaluateHandle((node) => {
          const events: string[] = [];
          document.addEventListener("animationstart", (event) => {
            if (event.animationName === "app-motion-view-content-in")
              events.push(event.animationName);
          });
          return { node, items: node.querySelector(".collection-content__items"), events };
        });
        const measure = () =>
          page.evaluate(() => {
            const root = document.querySelector<HTMLElement>(".library-content--books")!;
            return {
              top: root.getBoundingClientRect().top,
              padding: getComputedStyle(root).paddingTop,
              toolbar: document.querySelector(".library-header")!.getBoundingClientRect().top,
              sidebar: document.querySelector(".sidebar")!.getBoundingClientRect().top,
              scroll: document.querySelector(".page-shell")!.scrollTop,
            };
          });
        const baseline = await measure();
        const search = page.getByRole("searchbox", { name: "Search library" });
        for (const query of ["no-such-synthetic-book", "", "another-missing-title", ""]) {
          await search.fill(query);
          await expect(root).toHaveAttribute(
            "data-surface-state",
            query ? "search-empty" : "results",
          );
          expect(
            await observation.evaluate(({ node, items }) => ({
              root: node === document.querySelector(".library-content--books"),
              items: items === node.querySelector(".collection-content__items"),
            })),
          ).toEqual({ root: true, items: true });
          expect(await measure()).toEqual({
            ...baseline,
            padding: query ? "0px" : baseline.padding,
          });
        }
        await page.getByRole("button", { name: "Select books", exact: true }).click();
        await page.getByRole("button", { name: "Done", exact: true }).click();
        await page.evaluate(() => window.uiStabilityFixture.resizeCatalog(0));
        await expect(root).toHaveAttribute("data-surface-state", "empty");
        expect(await measure()).toEqual({ ...baseline, padding: "0px" });
        await page.evaluate(() => window.uiStabilityFixture.resizeCatalog(50));
        await expect(root).toHaveAttribute("data-surface-state", "results");
        expect(
          await observation.evaluate(({ node, items, events }) => ({
            root: node === document.querySelector(".library-content--books"),
            items: items === node.querySelector(".collection-content__items"),
            entrances: events.length,
          })),
        ).toEqual({ root: true, items: true, entrances: 0 });
        await info.attach("collection-geometry", {
          body: JSON.stringify({ view, height, textScale, baseline, final: await measure() }),
          contentType: "application/json",
        });
        await page.locator(".page-shell").evaluate((node) => {
          node.scrollTop = node.scrollHeight / 2;
        });
        await expect
          .poll(() => page.locator("[data-window-start]").getAttribute("data-window-start"))
          .not.toBe("0");
        expect(
          await observation.evaluate(({ node, events }) => ({
            connected: node.isConnected,
            entrances: events.length,
          })),
        ).toEqual({ connected: true, entrances: 0 });
      });
    }
  }
}

test("grid card sizes and fixed spacing survive narrow layouts and larger text", async ({
  page,
}) => {
  for (const [cardSize, minimum] of [
    ["small", 120],
    ["medium", 150],
    ["large", 190],
  ] as const) {
    await page.setViewportSize({ width: 1280, height: 850 });
    await page.goto(`${fixture}?count=50&cardSize=${cardSize}&motion=off`);
    await waitForLibraryFixture(page);
    const grid = page.locator(".book-grid");
    await expect(grid).toHaveAttribute("data-book-card-size", cardSize);
    await expect(grid).toBeVisible();
    await expect(grid.locator(".book-card").first()).toBeVisible();
    await page.evaluate(() => {
      document.documentElement.style.fontSize = "24px";
    });
    for (const width of [1280, 560]) {
      await page.setViewportSize({ width, height: 850 });
      const columns = await grid.evaluate((node) =>
        getComputedStyle(node).gridTemplateColumns.split(" ").map(parseFloat),
      );
      if (width === 560 && cardSize === "medium") expect(columns).toHaveLength(2);
      else expect(Math.min(...columns)).toBeGreaterThanOrEqual(minimum - 1);
      await expect(grid).toHaveCSS("column-gap", width === 560 ? "14px" : "20px");
      await expect(grid).toHaveCSS("row-gap", width === 560 ? "24px" : "28px");
      await expect(grid).toHaveCSS("padding-bottom", "32px");
      await page.evaluate(() => {
        document.documentElement.dataset.density = "compact";
      });
      await expect(grid).toHaveCSS("column-gap", "18px");
      await expect(grid).toHaveCSS("row-gap", "22px");
      await expect(grid).toHaveCSS("padding-bottom", "28px");
      await page.evaluate(() => {
        document.documentElement.dataset.density = "comfortable";
      });
    }
  }
});
