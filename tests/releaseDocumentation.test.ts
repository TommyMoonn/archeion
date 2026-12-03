import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (relativePath: string) =>
  fs.readFileSync(path.join(projectRoot, relativePath), "utf8");

const workflows = [
  ".github/workflows/ci.yml",
  ".github/workflows/desktop-build.yml",
  ".github/workflows/release.yml",
  ".github/workflows/codeql.yml",
];

describe("tracked release documentation and toolchain sources", () => {
  it("keeps both release-preparation skill files on the canonical pnpm projection workflow", () => {
    for (const file of [
      ".agents/skills/release-prepare/SKILL.md",
      ".agents/skills/release-prepare/references/archeion-release-workflow.md",
    ]) {
      const source = read(file);
      expect(source).toContain("pnpm 10.33.0");
      expect(source).toContain("website/src/generated/release-history.json");
      expect(source).not.toMatch(/\bnpm (?:ci|run)|package-lock\.json|docs:changelog:page:sync/);
      const commands = [
        "pnpm run version:set X.Y.Z",
        "pnpm run docs:sync",
        "pnpm run docs:check",
        "pnpm run release:check --tag vX.Y.Z",
        "pnpm run verify",
      ];
      let offset = -1;
      for (const command of commands) {
        const next = source.indexOf(command, offset + 1);
        expect(next, `${file}: ${command}`).toBeGreaterThan(offset);
        offset = next;
      }
    }
  });
  it("keeps every setup-node step on the shared major-version file", () => {
    const major = read(".node-version").trim();
    const engine = JSON.parse(read("package.json")) as { engines: { node: string } };
    expect(major).toBe("22");
    expect(engine.engines.node).toMatch(/^>=22\./);

    const sources = workflows.map(read);
    const setupSteps = sources.flatMap((source) => [
      ...source.matchAll(
        /uses: actions\/setup-node@[a-f0-9]{40}(?:[^\r\n]*)\r?\n {8}with:\r?\n((?: {10}.+\r?\n)+)/g,
      ),
    ]);
    const setupUses = sources.flatMap((source) => [
      ...source.matchAll(/uses: actions\/setup-node@/g),
    ]);
    expect(setupUses.length).toBeGreaterThan(0);
    expect(setupSteps).toHaveLength(setupUses.length);
    for (const [, inputs] of setupSteps) {
      expect(inputs).toContain("node-version-file: .node-version");
      expect(inputs).not.toMatch(/\bnode-version:/);
    }
  });

  it("keeps the normal Rust pin distinct from the checked MSRV", () => {
    const toolchain = /channel = "([^"]+)"/.exec(read("src-tauri/rust-toolchain.toml"))?.[1];
    const msrv = /rust-version = "([^"]+)"/.exec(read("src-tauri/Cargo.toml"))?.[1];
    expect(toolchain).toBe("1.97.1");
    expect(msrv).toBe("1.90");
    const developmentGuide = read("docs/DEVELOPMENT.md").replace(/\s+/g, " ");
    expect(developmentGuide).toContain(`toolchain to Rust ${toolchain}.`);
    expect(developmentGuide).toContain(`declares Rust ${msrv} as the minimum supported Rust`);

    const rustSteps = workflows.flatMap((file) => [
      ...read(file).matchAll(
        /uses: dtolnay\/rust-toolchain@[a-f0-9]{40}(?:[^\r\n]*)\r?\n {8}with:\r?\n {10}toolchain: ([^\r\n]+)/g,
      ),
    ]);
    const versions = rustSteps.map(([, version]) => version);
    expect(versions).toContain(toolchain);
    for (const version of versions) {
      expect([toolchain, `${msrv}.0`]).toContain(version);
    }
    expect(versions.filter((version) => version === `${msrv}.0`)).toHaveLength(1);
    expect(read(".github/workflows/ci.yml")).toContain(
      `run: cargo +${msrv}.0 check --locked --all-targets --manifest-path src-tauri/Cargo.toml`,
    );
  });

  it("makes the tracked guide reachable and keeps its repository links valid", () => {
    const guide = read("docs/RELEASING.md");
    expect(read("docs/DEVELOPMENT.md")).toContain("[release operator guide](RELEASING.md)");
    expect(read("scripts/README.md")).toContain("[release operator guide](../docs/RELEASING.md)");
    const relativeLinks = [...guide.matchAll(/\[[^\]]+\]\(([^)]+)\)/g)]
      .map(([, target]) => target)
      .filter((target) => !/^https?:\/\//.test(target));
    expect(relativeLinks.length).toBeGreaterThan(0);
    for (const target of relativeLinks) {
      expect(fs.existsSync(path.resolve(projectRoot, "docs", target))).toBe(true);
    }
  });

  it("documents creation-allowed release tags without restoring the bypass requirement", () => {
    const guide = read("docs/RELEASING.md").replace(/\s+/g, " ");
    expect(guide).toContain("allows creation of new `v*` tags");
    expect(guide).toContain(
      "blocks updates, deletions, and non-fast-forward pushes to existing `v*` tags through the normal protected path",
    );
    expect(guide).toContain("no GitHub Actions/App bypass is required for release-tag creation");
    expect(guide).toContain(
      "any actor with ordinary tag-creation permission to create a new version-shaped tag manually",
    );
    expect(guide).toContain("fails closed on a conflict instead of moving or deleting it");
    expect(guide).not.toContain("protects creation");
    expect(guide).not.toContain("integration bypass needed");
  });
});
