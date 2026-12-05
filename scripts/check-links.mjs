#!/usr/bin/env node
/**
 * Relative Markdown link checker for Fluxus documentation.
 *
 * Scans root markdown files and docs/*.md, verifying that every relative
 * file link resolves to an existing file on disk.
 */

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, "..");

const files = [
  "README.md",
  "CHANGELOG.md",
  "CONTRIBUTING.md",
  "SECURITY.md",
  ...readdirSync(resolve(ROOT, "docs"))
    .filter((f) => f.endsWith(".md"))
    .map((f) => `docs/${f}`),
];

const LINK_RE = /!?\[[^\]]*\]\(([^)]+)\)/g;

let checked = 0;
let broken = 0;

for (const relFile of files) {
  const fullPath = resolve(ROOT, relFile);
  if (!existsSync(fullPath)) continue;

  const raw = readFileSync(fullPath, "utf8")
    .replace(/```[\s\S]*?```/g, "")
    .replace(/<!--[\s\S]*?-->/g, "");

  for (const match of raw.matchAll(LINK_RE)) {
    const rawTarget = match[1].trim().split(/\s+/)[0];
    if (
      !rawTarget ||
      rawTarget.startsWith("#") ||
      rawTarget.startsWith("http://") ||
      rawTarget.startsWith("https://") ||
      rawTarget.startsWith("mailto:")
    ) {
      continue;
    }

    const cleanTarget = rawTarget.split("#")[0];
    if (!cleanTarget) continue;

    checked += 1;
    const resolved = resolve(dirname(fullPath), cleanTarget);
    if (!existsSync(resolved)) {
      console.error(`BROKEN LINK in ${relFile}: ${rawTarget}`);
      broken += 1;
    }
  }
}

console.log(`Checked ${checked} relative links across ${files.length} files.`);
if (broken > 0) {
  console.error(`Found ${broken} broken link(s).`);
  process.exit(1);
}
console.log("OK: All relative markdown links resolve.");
