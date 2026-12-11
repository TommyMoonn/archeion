import fs from "node:fs";
import { pathToFileURL } from "node:url";

export const requiredJobs = [
  "native-checks",
  "native-independent",
  "native-windows-smoke",
  "website-build",
];

export function checkGate(needs) {
  if (
    !needs ||
    Object.keys(needs).length !== requiredJobs.length ||
    requiredJobs.some((job) => !Object.hasOwn(needs, job))
  )
    throw new Error("CI Gate is missing validation jobs or has unknown jobs");

  for (const job of requiredJobs) {
    const result = needs[job]?.result;
    console.log(`${job}: ${result}`);
    if (result !== "success") throw new Error(`CI validation job did not succeed: ${job}`);
  }
  const native = needs["native-windows-smoke"].outputs;
  if (native?.startup_smoke !== "passed")
    throw new Error("Native Windows startup smoke did not report a passing execution");
  if (native.native_integration !== "passed")
    throw new Error("Native Windows integration suite did not report a passing execution");
}

export function checkTestReport(runner, report) {
  let passed;
  if (runner === "vitest") {
    if (report?.success !== true || report.numFailedTests !== 0)
      throw new Error("Vitest did not report a successful test run");
    passed = report.numPassedTests;
  } else if (runner === "playwright") {
    const stats = report?.stats;
    if (
      stats?.unexpected !== 0 ||
      stats.flaky !== 0 ||
      !Array.isArray(report.errors) ||
      report.errors.length !== 0
    )
      throw new Error("Playwright did not report a run free of failures and flakes");
    passed = stats.expected;
  } else {
    throw new Error(`Unknown CI test runner: ${runner}`);
  }
  if (!Number.isSafeInteger(passed) || passed < 1)
    throw new Error(`${runner} did not report any passing tests`);
  return passed;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv[2] === "gate") {
    checkGate(JSON.parse(process.env.REQUIRED_JOBS));
  } else if (process.argv[2] === "require-tests") {
    const [, , , runner, path] = process.argv;
    const report = JSON.parse(fs.readFileSync(path, "utf8"));
    console.log(`${runner}: ${checkTestReport(runner, report)} passing tests`);
  } else {
    throw new Error("Expected gate or require-tests command");
  }
}
