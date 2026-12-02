import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
function read(relativePath: string): string {
  return fs.readFileSync(path.join(projectRoot, relativePath), "utf8");
}

const tokensSource = read("src/styles/tokens.css");
const tauriConfig = JSON.parse(read("src-tauri/tauri.conf.json")) as {
  app: { windows: Array<{ minHeight?: number; minWidth?: number }> };
};

function cssBlock(selector: string, source: string): string | undefined {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return source.match(new RegExp(`${escaped}\\s*{([\\s\\S]*?)}`))?.[1];
}

describe("Phase 0.4.0.6 UI integration gate", () => {
  it("preserves documented shared dimensions without banning fractional CSS elsewhere", () => {
    const tokens = cssBlock("@theme static", tokensSource);
    for (const [token, value] of [
      ["--spacing-control-compact", "32px"],
      ["--spacing-control-standard", "36px"],
      ["--spacing-control-prominent", "40px"],
      ["--border-width", "1px"],
      ["--spacing-sidebar-expanded", "248px"],
      ["--spacing-sidebar-collapsed", "56px"],
    ]) {
      expect(tokens).toMatch(new RegExp(`${token}:\\s*${value};`));
    }
  });

  it("keeps width and spacing token namespaces distinct for generated max-width utilities", () => {
    const spacing = new Set(
      Array.from(tokensSource.matchAll(/--spacing-([\w-]+):/g), (match) => match[1]),
    );
    const containers = Array.from(
      tokensSource.matchAll(/--container-([\w-]+):/g),
      (match) => match[1],
    );
    expect(containers.filter((name) => spacing.has(name))).toEqual([]);
  });

  it("preserves supported window contracts", () => {
    const mainWindow = tauriConfig.app.windows[0];
    expect(mainWindow?.minWidth).toBe(900);
    expect(mainWindow?.minHeight).toBe(600);
  });
});
