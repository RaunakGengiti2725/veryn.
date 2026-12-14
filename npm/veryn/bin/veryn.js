#!/usr/bin/env node
"use strict";

const { spawnSync } = require("node:child_process");
const { platform, arch } = process;
const linux = platform === "linux";
const name = `veryn-${platform}-${arch}${linux ? "-gnu" : ""}`;

function fail(message) {
  console.error(`veryn: ${name}: ${message}`);
  process.exit(1);
}

function hasGlibc() {
  try {
    const report = process.report;
    if (report && "excludeEnv" in report) report.excludeEnv = true;
    return Boolean(report?.getReport?.()?.header?.glibcVersionRuntime);
  } catch {
    return false;
  }
}

if ((!linux && platform !== "darwin") || !["arm64", "x64"].includes(arch)) {
  fail("unsupported platform; use macOS or Linux on arm64 or x64");
}
if (linux && !hasGlibc()) {
  fail("could not confirm glibc; musl is unsupported");
}

let binary;
try {
  binary = require.resolve(`${name}/bin/veryn`);
} catch {
  fail("missing platform package or binary; check optional dependencies");
}

const result = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (result.signal) fail(`terminated by ${result.signal}`);
if (result.error) fail(result.error.message);
if (result.status === null) fail("binary returned no exit status");
process.exit(result.status);
