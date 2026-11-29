import { expect, test } from "@playwright/test";
import { installAnimationWaits } from "./animation-waits";

test("animation waits fail locally with target and play-state diagnostics", async ({ page }) => {
  await page.setContent('<div class="wait-target">content</div>');
  await page.evaluate(installAnimationWaits);
  const acquisition = await page.evaluate(async () => {
    try {
      await window.animationWaits.acquire(document.querySelector("div")!, 50);
    } catch (error) {
      return String(error);
    }
    throw new Error("Missing animation was accepted");
  });
  expect(acquisition).toContain("Animation acquisition timed out");
  expect(acquisition).toContain("wait-target");
  const completion = await page.evaluate(async () => {
    const node = document.querySelector("div")!;
    const animation = node.animate({ opacity: [0, 1] }, 100);
    animation.pause();
    try {
      await window.animationWaits.finish([node], 50);
    } catch (error) {
      return String(error);
    } finally {
      animation.cancel();
    }
    throw new Error("Paused animation was accepted");
  });
  expect(completion).toContain("Animation completion timed out");
  expect(completion).toContain('"state":"paused"');
  expect(completion).toContain("opacity");
});

test("completion waits settle cancelled animations without overlooking replacements", async ({
  page,
}) => {
  await page.setContent('<div class="wait-target">content</div>');
  await page.evaluate(installAnimationWaits);
  await page.evaluate(async () => {
    const node = document.querySelector("div")!;
    const animation = node.animate({ opacity: [0, 1] }, 100);
    animation.pause();
    const completion = window.animationWaits.finish([node]);
    animation.cancel();
    await completion;
  });
  const replacement = await page.evaluate(async () => {
    const node = document.querySelector("div")!;
    const original = node.animate({ opacity: [0, 1] }, 100);
    original.pause();
    const completion = window.animationWaits.finish([node], 50);
    const next = node.animate({ transform: ["scale(0.9)", "scale(1)"] }, 100);
    next.pause();
    original.cancel();
    try {
      await completion;
    } catch (error) {
      return String(error);
    } finally {
      next.cancel();
    }
    throw new Error("Paused replacement animation was accepted");
  });
  expect(replacement).toContain("Animation completion timed out");
  expect(replacement).toContain('"state":"paused"');
  expect(replacement).toContain("transform");
});
