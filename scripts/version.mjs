#!/usr/bin/env node
/**
 * Version consistency checker and bumper for Fluxus.
 *
 * Usage:
 *   node scripts/version.mjs check
 *   node scripts/version.mjs bump <x.y.z>
 */

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, "..");

const PACKAGE_JSON = resolve(ROOT, "package.json");
const TAURI_CONF = resolve(ROOT, "src-tauri/tauri.conf.json");
const CARGO_TOML = resolve(ROOT, "src-tauri/Cargo.toml");

const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

function readJsonVersion(filePath) {
  const data = JSON.parse(readFileSync(filePath, "utf8"));
  return data.version;
}

function readCargoVersion(filePath) {
  const content = readFileSync(filePath, "utf8");
  const pkgMatch = content.match(/\[package\][\s\S]*?(?=\n\[|$)/);
  if (!pkgMatch) {
    throw new Error(`Could not find [package] section in ${filePath}`);
  }
  const verMatch = pkgMatch[0].match(/^version\s*=\s*"([^"]+)"/m);
  if (!verMatch) {
    throw new Error(`Could not find version in [package] of ${filePath}`);
  }
  return verMatch[1];
}

function updateJsonVersion(filePath, nextVersion) {
  const raw = readFileSync(filePath, "utf8");
  const data = JSON.parse(raw);
  data.version = nextVersion;
  writeFileSync(filePath, `${JSON.stringify(data, null, 2)}\n`, "utf8");
}

function updateCargoVersion(filePath, nextVersion) {
  const content = readFileSync(filePath, "utf8");
  const pkgMatch = content.match(/\[package\][\s\S]*?(?=\n\[|$)/);
  if (!pkgMatch) {
    throw new Error(`Could not find [package] section in ${filePath}`);
  }
  const updatedPkg = pkgMatch[0].replace(
    /^(version\s*=\s*)"[^"]+"/m,
    `$1"${nextVersion}"`,
  );
  if (updatedPkg === pkgMatch[0]) {
    throw new Error(`Failed to update version in ${filePath}`);
  }
  const updated = content.replace(pkgMatch[0], updatedPkg);
  writeFileSync(filePath, updated, "utf8");
}

function cmdCheck() {
  const pkgVer = readJsonVersion(PACKAGE_JSON);
  const tauriVer = readJsonVersion(TAURI_CONF);
  const cargoVer = readCargoVersion(CARGO_TOML);

  console.log(`package.json:            ${pkgVer}`);
  console.log(`src-tauri/tauri.conf.json: ${tauriVer}`);
  console.log(`src-tauri/Cargo.toml:    ${cargoVer}`);

  for (const [label, ver] of [
    ["package.json", pkgVer],
    ["src-tauri/tauri.conf.json", tauriVer],
    ["src-tauri/Cargo.toml", cargoVer],
  ]) {
    if (!SEMVER_RE.test(ver)) {
      console.error(`ERROR: Invalid semver in ${label}: "${ver}"`);
      process.exit(1);
    }
  }

  if (pkgVer !== tauriVer || pkgVer !== cargoVer) {
    console.error(
      "ERROR: Version mismatch! Run `npm run version:bump -- <x.y.z>` to synchronize.",
    );
    process.exit(1);
  }

  console.log(`OK: All versions match (${pkgVer}).`);
}

function cmdBump(nextVersion) {
  if (!nextVersion || !SEMVER_RE.test(nextVersion)) {
    console.error(
      `Usage: npm run version:bump -- <x.y.z>\nReceived invalid version: "${nextVersion ?? ""}"`,
    );
    process.exit(1);
  }

  updateJsonVersion(PACKAGE_JSON, nextVersion);
  updateJsonVersion(TAURI_CONF, nextVersion);
  updateCargoVersion(CARGO_TOML, nextVersion);

  console.log(`Updated version to ${nextVersion} in:`);
  console.log("  - package.json");
  console.log("  - src-tauri/tauri.conf.json");
  console.log("  - src-tauri/Cargo.toml");
  console.log("");
  console.log("Next steps:");
  console.log("  1. npm install --package-lock-only");
  console.log("  2. cargo check --manifest-path src-tauri/Cargo.toml");
  console.log("  3. Update CHANGELOG.md with a section for [" + nextVersion + "]");
  console.log(`  4. Commit and tag: git tag v${nextVersion}`);
}

const [subcommand, arg] = process.argv.slice(2);

if (subcommand === "check") {
  cmdCheck();
} else if (subcommand === "bump") {
  cmdBump(arg);
} else {
  console.error("Usage: node scripts/version.mjs <check | bump <x.y.z>>");
  process.exit(1);
}

