import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";
import { checkGate, checkTestReport, requiredJobs } from "../scripts/ci-validation-policy.mjs";

const projectRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (relativePath: string) =>
  fs.readFileSync(path.join(projectRoot, relativePath), "utf8").replace(/\r\n/g, "\n");
const readWorkflow = (name: string) => read(`.github/workflows/${name}`);
const workflow = readWorkflow("ci.yml");
const workflowJobs = workflow.split("\njobs:\n")[1];
const jobIds = [...workflowJobs.matchAll(/^ {2}([\w-]+):$/gm)].map((match) => match[1]);
const desktopWorkflow = readWorkflow("desktop-build.yml");
const dependencyReviewWorkflow = readWorkflow("dependency-review.yml");
const codeqlWorkflow = readWorkflow("codeql.yml");
const tauriConfig = JSON.parse(read("src-tauri/tauri.conf.json")) as {
  build: { beforeBuildCommand: string };
};
const smokeJob = "native-windows-smoke";
const verifyScript = "pwsh -NoProfile -File scripts/verify-native.ps1";

function jobSource(id: string) {
  const jobs = workflowJobs.split(/^ {2}[\w-]+:\n/gm);
  const index = jobIds.indexOf(id);
  if (index === -1) throw new Error(`Missing CI job: ${id}`);
  return jobs[index + 1];
}

function passingNeeds() {
  return Object.fromEntries(
    requiredJobs.map((job) => [
      job,
      {
        result: "success",
        outputs: job === smokeJob ? { startup_smoke: "passed", native_integration: "passed" } : {},
      },
    ]),
  );
}

function runGate(needs: unknown) {
  return spawnSync(process.execPath, ["scripts/ci-validation-policy.mjs", "gate"], {
    cwd: projectRoot,
    encoding: "utf8",
    env: { ...process.env, REQUIRED_JOBS: JSON.stringify(needs) },
    windowsHide: true,
  });
}

describe("CI workflow contract", () => {
  it("runs the complete native and website job set for every CI candidate", () => {
    expect(workflow).toMatch(
      /^name: ci\n\non:\n {2}pull_request:\n {2}push:\n {4}branches:\n {6}- main/,
    );
    expect(workflow).toContain(
      "group: ci-${{ github.event_name == 'pull_request' && github.ref || github.run_id }}",
    );
    expect(workflow).toContain("cancel-in-progress: ${{ github.event_name == 'pull_request' }}");
    expect(workflow).not.toMatch(/paths(?:-ignore)?:|classify-changes|continue-on-error|secrets\./);
    expect(requiredJobs).toEqual([
      "native-checks",
      "native-independent",
      smokeJob,
      "website-build",
    ]);
    expect(jobIds).toEqual([...requiredJobs, "ci-gate"]);
    const gate = jobSource("ci-gate");
    expect(gate).toContain(
      `    needs:\n${requiredJobs.map((job) => `      - ${job}`).join("\n")}\n    runs-on:`,
    );
    expect(gate).toContain("    name: ci gate");
    expect(gate).toContain("    if: ${{ always() }}");
    expect(gate).toContain("          REQUIRED_JOBS: ${{ toJSON(needs) }}");
    expect(gate).toContain("run: node scripts/ci-validation-policy.mjs gate");
    for (const job of requiredJobs) expect(jobSource(job)).not.toMatch(/^ {4}(if|needs):/m);
  });

  it("seeds the same native cache keys on the integration branch without opening windows", () => {
    const refresh = readWorkflow("native-cache.yml");
    expect(refresh).toContain("branches: [feat/gpui-port]");
    expect(refresh).not.toMatch(/pull_request| -Scope (Smoke|Native)\b/);
    expect(refresh).toContain("-Scope NativeBuild");
    expect(refresh).toContain("      - .github/workflows/native-cache.yml");
    for (const id of ["native-checks", "native-independent", smokeJob]) {
      // rust-cache includes the job ID and Cargo/Rust environment in its key.
      expect(refresh).toContain(`\n  ${id}:\n`);
      const job = jobSource(id);
      expect(job).toContain("save-if: ${{ github.event_name == 'push' }}");
      expect(job).not.toContain("cache-hit");
    }
  });

  it("runs the shared Windows verification and carries evidence from both native suites", () => {
    for (const [jobId, scope] of [
      ["native-checks", "Static"],
      ["native-checks", "Tests"],
      ["native-independent", "Independent"],
      [smokeJob, "Release"],
    ]) {
      const job = jobSource(jobId);
      expect(job).toContain("runs-on: windows-latest");
      expect(job).toMatch(/uses: Swatinem\/rust-cache@[a-f0-9]{40}/);
      expect(job).toContain(`shell: pwsh\n        run: ${verifyScript} -Scope ${scope}`);
    }
    // Workspace tests still report when fmt or clippy fails earlier in the job.
    expect(jobSource("native-checks")).toContain(
      `if: \${{ !cancelled() }}\n        shell: pwsh\n        run: ${verifyScript} -Scope Tests`,
    );
    const native = jobSource(smokeJob);
    const release = native.indexOf(`run: ${verifyScript} -Scope Release`);
    expect(native).toContain("startup_smoke: ${{ steps.smoke.outputs.startup_smoke }}");
    expect(native).toContain("native_integration: ${{ steps.native.outputs.native_integration }}");
    const smoke = native.indexOf(
      `id: smoke\n        shell: pwsh\n        run: ${verifyScript} -Scope Smoke`,
    );
    const suite = native.indexOf(
      `id: native\n        shell: pwsh\n        run: ${verifyScript} -Scope Native`,
    );
    expect(smoke).toBeGreaterThan(release);
    expect(suite).toBeGreaterThan(smoke);
  });

  it("keeps routine recipes non-interactive and runs the native suites only when named", () => {
    const justfile = read("justfile");
    const recipe = (name: string) => {
      const body = justfile.split(`\n${name}:\n`)[1];
      if (body === undefined) throw new Error(`Missing just recipe: ${name}`);
      return body.split("\n\n")[0].trimEnd();
    };
    expect(recipe("test")).toBe("    cargo test --locked --workspace; exit $LASTEXITCODE");
    expect(recipe("verify")).toBe(`    ${verifyScript}; exit $LASTEXITCODE`);
    expect(recipe("verify-offline")).toBe(`    ${verifyScript} -Offline; exit $LASTEXITCODE`);
    expect(recipe("smoke")).toBe(`    ${verifyScript} -Scope Smoke; exit $LASTEXITCODE`);
    expect(recipe("test-native")).toBe(`    ${verifyScript} -Scope Native; exit $LASTEXITCODE`);
    expect(read("scripts/verify-native.ps1")).toContain("[string] $Scope = 'Routine',");
    // Default Cargo discovery compiles the interactive host suite only when its feature is named.
    const manifest = read("crates/archeion/Cargo.toml");
    expect(manifest).toMatch(/^native-tests = \[\]$/m);
    expect(manifest).not.toMatch(/^default = .*native-tests/m);
  });

  it("verifies the website artifact before testing its production browser contracts", () => {
    const job = jobSource("website-build");
    expect(job).toContain("runs-on: ubuntu-latest");
    expect(job).toContain("node-version-file: .node-version");
    expect(job).toContain("cache-dependency-path: pnpm-lock.yaml");
    expect(job).toContain(
      "run: pnpm install --filter @archeion/website... --filter archeion... --frozen-lockfile",
    );
    expect(job).toContain("run: pnpm run docs:check");
    expect(job).toContain(
      'pnpm --filter @archeion/website test --reporter=default --reporter=github-actions --reporter=json "--outputFile.json=$TEST_REPORT"\n' +
        '          node scripts/ci-validation-policy.mjs require-tests vitest "$TEST_REPORT"',
    );
    expect(job).toContain("run: pnpm --filter @archeion/website typecheck");
    const build = job.indexOf("run: pnpm --filter @archeion/website build");
    const validate = job.indexOf("run: node scripts/check-website-build.mjs");
    const browser = job.indexOf(
      "pnpm exec playwright test --config tests/browser/website-foundation.config.ts --workers=2 --fail-on-flaky-tests --add-reporter=json",
    );
    expect(build).toBeGreaterThanOrEqual(0);
    expect(validate).toBeGreaterThan(build);
    expect(browser).toBeGreaterThan(validate);
    expect(job.slice(browser)).toContain('require-tests playwright "$PLAYWRIGHT_JSON_OUTPUT_FILE"');
    expect(job).toContain("ARCHEION_WEBSITE_MODE: production");
    expect(job).toContain("name: website-browser-contract-failure");
    expect(job).toContain("test-results/website-foundation/");
    expect(job).toContain("playwright-report/website/");
    const config = read("tests/browser/website-foundation.config.ts");
    expect(config).toContain('trace: "retain-on-failure-and-retries"');
    expect(config).toContain("retries: process.env.CI ? 1 : 0");
    expect(config).toContain('outputFolder: "../../playwright-report/website"');
  });

  it("lets Tauri build the manual installer frontend once and checks its assets afterward", () => {
    const preflight = desktopWorkflow.indexOf("run: pnpm run check:all");
    const build = desktopWorkflow.indexOf("run: pnpm run tauri:build:windows");
    const assetCheck = desktopWorkflow.indexOf("run: pnpm run test:inter-assets");

    expect(preflight).toBeGreaterThanOrEqual(0);
    expect(build).toBeGreaterThan(preflight);
    expect(assetCheck).toBeGreaterThan(build);
    expect(desktopWorkflow).not.toContain("run: pnpm run verify");
    expect(desktopWorkflow).not.toContain("run: pnpm run build");
    expect(tauriConfig.build.beforeBuildCommand).toBe("pnpm run build");
  });

  it("keeps unsigned manual packaging explicit and separate from signed release staging", () => {
    expect(desktopWorkflow).toContain(
      "-BundleRoot ./src-tauri/target/x86_64-pc-windows-msvc/release/bundle\n          --installers-only",
    );
    expect(desktopWorkflow).toContain(
      "./scripts/verify-windows-release.ps1 --artifacts-dir artifacts/windows --installers-only",
    );
    expect(desktopWorkflow).not.toContain("TAURI_SIGNING_PRIVATE_KEY");
    expect(
      fs.readFileSync(path.join(projectRoot, ".github/workflows/release.yml"), "utf8"),
    ).not.toContain("--installers-only");
  });

  it("smoke tests both staged installers before either workflow uploads them", () => {
    const releaseWorkflow = fs.readFileSync(
      path.join(projectRoot, ".github", "workflows", "release.yml"),
      "utf8",
    );
    const smokeCommand =
      "./scripts/smoke-windows-installer.ps1 --installer artifacts/windows/Archeion-Setup-x64.exe";

    for (const [name, source, upload] of [
      ["manual", desktopWorkflow, "Upload Windows installers"],
      ["automatic release", releaseWorkflow, "Upload candidate artifact"],
    ]) {
      expect(source, name).toContain(smokeCommand);
      expect(source, name).toContain(
        "./scripts/smoke-windows-msi.ps1 -Installer artifacts/windows/Archeion-x64.msi",
      );
      expect(source.indexOf("Verify staged installers and checksums"), name).toBeLessThan(
        source.indexOf("Smoke test staged NSIS installer"),
      );
      expect(source.indexOf("Smoke test staged NSIS installer"), name).toBeLessThan(
        source.indexOf("Smoke test staged MSI installer"),
      );
      expect(source.indexOf("Smoke test staged MSI installer"), name).toBeLessThan(
        source.indexOf(upload),
      );
    }
  });

  it("reviews high severity dependency changes without withholding a check from ordinary PRs", () => {
    expect(dependencyReviewWorkflow).toContain("name: dependency review");
    expect(dependencyReviewWorkflow).toMatch(/\bon:\r?\n {2}pull_request:/);
    expect(dependencyReviewWorkflow).not.toMatch(/\bpaths(?:-ignore)?:/);
    expect(dependencyReviewWorkflow).toMatch(/permissions:\r?\n {2}contents: read/);
    expect(dependencyReviewWorkflow).toMatch(
      /uses: actions\/dependency-review-action@[a-f0-9]{40}/,
    );
    expect(dependencyReviewWorkflow).toContain("fail-on-severity: high");
    expect(dependencyReviewWorkflow).toContain("fail-on-scopes: runtime, development, unknown");
    expect(dependencyReviewWorkflow).toContain("license-check: false");
    expect(dependencyReviewWorkflow).not.toContain("warn-only: true");
  });

  it("runs SHA-pinned default CodeQL scans for both languages weekly or on manual dispatch", () => {
    expect(codeqlWorkflow).toContain("name: codeql");
    expect(codeqlWorkflow).toMatch(
      /\bon:\r?\n {2}workflow_dispatch:\r?\n {2}schedule:\r?\n {4}- cron: "17 6 \* \* 2"/,
    );
    expect(codeqlWorkflow).not.toMatch(/^ {2}(?:pull_request|push):/m);
    expect(workflow).not.toMatch(/codeql/i);
    expect(codeqlWorkflow).toContain("name: codeql (${{ matrix.language }})");
    expect(codeqlWorkflow).toContain(
      "- language: javascript-typescript\n            runner: ubuntu-latest",
    );
    expect(codeqlWorkflow).toContain("- language: rust\n            runner: windows-latest");
    expect(codeqlWorkflow.match(/^ {10}- language:/gm)).toHaveLength(2);
    expect(codeqlWorkflow).toContain("security-events: write");
    expect(codeqlWorkflow).toContain("build-mode: none");
    const actionReferences = [...codeqlWorkflow.matchAll(/^\s+uses: ([^\s#]+)/gm)].map(
      ([, reference]) => reference,
    );
    expect(actionReferences).toHaveLength(4);
    for (const reference of actionReferences) {
      expect(reference).toMatch(/^[^@]+@[a-f0-9]{40}$/);
    }
    expect(actionReferences[2]).toMatch(/^github\/codeql-action\/init@/);
    expect(actionReferences[3]).toMatch(/^github\/codeql-action\/analyze@/);
    expect(actionReferences[2].split("@")[1]).toBe(actionReferences[3].split("@")[1]);
    expect(codeqlWorkflow).not.toMatch(/\b(?:queries|packs|config-file|continue-on-error):/);
  });
});

describe("ci gate result check", () => {
  it("passes when all required jobs succeed and Windows smoke executed", () => {
    const result = runGate(passingNeeds());
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toContain("native-windows-smoke: success");
  });

  it.each(["failure", "cancelled", "skipped", "unknown", "flaky"])(
    "fails if any required job reports %s",
    (result) => {
      for (const job of requiredJobs) {
        const needs = passingNeeds();
        needs[job] = { result, outputs: needs[job].outputs };
        expect(() => checkGate(needs)).toThrow(`CI validation job did not succeed: ${job}`);
      }
    },
  );

  it("fails if a job is missing or the workflow provides an unknown job", () => {
    for (const job of requiredJobs) {
      const missing = passingNeeds();
      delete missing[job];
      expect(() => checkGate(missing)).toThrow("ci gate is missing validation jobs");
    }
    expect(() => checkGate({ ...passingNeeds(), extra: { result: "success" } })).toThrow(
      "unknown jobs",
    );
  });

  it.each([
    [{ native_integration: "passed" }, "startup smoke"],
    [{ startup_smoke: "0", native_integration: "passed" }, "startup smoke"],
    [{ startup_smoke: "flaky", native_integration: "passed" }, "startup smoke"],
    [{ startup_smoke: "passed" }, "integration suite"],
    [{ startup_smoke: "passed", native_integration: "skipped" }, "integration suite"],
  ])("fails a successful native Windows job without passing evidence %j", (outputs, suite) => {
    const result = runGate({ ...passingNeeds(), [smokeJob]: { result: "success", outputs } });
    expect(result.status).toBe(1);
    expect(result.stderr).toContain(`Native Windows ${suite} did not report a passing execution`);
  });
});

describe("CI test report checks", () => {
  it("accepts a run with passing cases alongside intentionally skipped cases", () => {
    expect(
      checkTestReport("vitest", {
        success: true,
        numFailedTests: 0,
        numPassedTests: 2,
        numPendingTests: 3,
      }),
    ).toBe(2);
    expect(
      checkTestReport("playwright", {
        stats: { expected: 2, unexpected: 0, flaky: 0, skipped: 3 },
        errors: [],
      }),
    ).toBe(2);
  });

  it.each([
    ["vitest", { success: true, numFailedTests: 0, numPassedTests: 0, numPendingTests: 2 }],
    ["vitest", { success: true, numFailedTests: 0 }],
    ["vitest", { success: false, numFailedTests: 1, numPassedTests: 2 }],
    ["playwright", { stats: { expected: 0, unexpected: 0, flaky: 0, skipped: 0 }, errors: [] }],
    ["playwright", { stats: { expected: 0, unexpected: 0, flaky: 0, skipped: 2 }, errors: [] }],
    ["playwright", { stats: { expected: 2, unexpected: 0, flaky: 1 }, errors: [] }],
    ["playwright", { stats: { expected: 2, unexpected: 1, flaky: 0 }, errors: [] }],
    [
      "playwright",
      { stats: { expected: 2, unexpected: 0, flaky: 0 }, errors: [{ message: "global failure" }] },
    ],
    ["playwright", { stats: { expected: 2, unexpected: 0, flaky: 0 } }],
  ])("rejects missing or unsuccessful %s execution evidence", (runner, report) => {
    expect(() => checkTestReport(runner, report)).toThrow();
  });
});
