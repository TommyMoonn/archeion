import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const ci = fs.readFileSync(path.join(root, ".github/workflows/ci.yml"), "utf8");
const rustScript = fs.readFileSync(path.join(root, "scripts/coverage-rust.ps1"), "utf8");
const vitestConfig = fs.readFileSync(path.join(root, "vitest.config.ts"), "utf8");
const packageJson = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")) as {
  scripts: Record<string, string>;
  devDependencies: Record<string, string>;
};

describe("legacy coverage diagnostics", () => {
  it("keeps desktop coverage local during the migration", () => {
    expect(fs.existsSync(path.join(root, ".github/workflows/coverage.yml"))).toBe(false);
    expect(ci).not.toContain("test:coverage:");
  });

  it("preserves local HTML and machine-readable reports", () => {
    expect(packageJson.devDependencies["@vitest/coverage-v8"]).toBe(
      packageJson.devDependencies.vitest,
    );
    expect(packageJson.scripts["test:coverage:frontend"]).toBe(
      "vitest run --coverage --maxWorkers=4",
    );
    expect(packageJson.scripts["test:coverage:rust"]).toContain("scripts/coverage-rust.ps1");
    expect(vitestConfig).toContain('reportsDirectory: "coverage/frontend"');
    expect(vitestConfig).toContain('reporter: ["text-summary", "html", "lcov"]');
    expect(rustScript).toContain("--html --output-dir $reportRoot");
    expect(rustScript).toContain("--lcov --output-path $lcovPath");
  });
});
