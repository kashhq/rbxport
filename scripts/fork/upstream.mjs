/**
 * The fork's relationship with upstream, as two commands:
 *
 *   node scripts/fork/upstream.mjs status   what upstream has that we lack, and what would conflict
 *   node scripts/fork/upstream.mjs check    whether our diff is still a pure add-on
 *
 * `check` holds the rules in `docs/fork.md`: a line we add to an upstream
 * file carries `FLX:`, upstream code is never just deleted, and every file we
 * touch or add is named there. The base is the commit in its Sync record, so
 * a sync that forgets to update the record fails too.
 *
 * Used by: `src/perform/fork.test.ts`, which runs `check` in `pnpm test`.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const MARKER = "FLX:";
/** Written by cargo, so it cannot carry a marker. */
const GENERATED = new Set(["Cargo.lock"]);
const STABLE_TAG = /^v\d+\.\d+\.\d+$/;

/** The last-synced upstream commit, from the Sync record's table row. */
export function syncedCommit(forkDoc) {
  const row = forkDoc.match(/^\| https?:\S+ .*\| tracking \|.*\| ([0-9a-f]{7,40}) \|$/m);
  if (!row) throw new Error("docs/fork.md has no Sync record row with an upstream commit");
  return row[1];
}

/** Whether `docs/fork.md` names `file`, itself or by a directory ending in `/`. */
export function isListed(forkDoc, file) {
  return [...forkDoc.matchAll(/`([^`\n]+)`/g)].some(([, path]) => path === file || (path.endsWith("/") && file.startsWith(path)));
}

/**
 * What is wrong with our `-U0` diff of one upstream file. In Markdown one
 * marker covers its hunk: a table row has nowhere to put a comment.
 */
export function unmarked(file, diff) {
  if (GENERATED.has(file)) return [];
  const problems = [];
  for (const hunk of diff.split(/^(?=@@ )/m).filter((part) => part.startsWith("@@ "))) {
    const [header, ...body] = hunk.split("\n");
    const at = `${file}:${header.match(/\+(\d+)/)?.[1] ?? "?"}`;
    const added = body.filter((line) => line.startsWith("+") && line.slice(1).trim() !== "");
    const removed = body.filter((line) => line.startsWith("-") && line.slice(1).trim() !== "");
    if (added.length === 0 && removed.length > 0) {
      problems.push(`${at}: deletes upstream code: ${removed[0].slice(1).trim()}`);
    } else if (file.endsWith(".md")) {
      if (added.length > 0 && !added.some((line) => line.includes(MARKER))) problems.push(`${at}: hunk has no ${MARKER} marker`);
    } else {
      for (const line of added) if (!line.includes(MARKER)) problems.push(`${at}: no ${MARKER} marker: ${line.slice(1).trim()}`);
    }
  }
  return problems;
}

/** Every broken rule in the working tree at `root`, as printable lines. */
export function check(root) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  const forkDoc = readFileSync(join(root, "docs/fork.md"), "utf8");
  const base = syncedCommit(forkDoc);
  const problems = [];
  const changes = git("diff", "--name-status", "--no-renames", base, "--").trim().split("\n").filter(Boolean);
  for (const change of changes) {
    const [status, file] = change.split("\t");
    if (status === "D") {
      problems.push(`${file}: upstream's file is deleted`);
      continue;
    }
    if (!GENERATED.has(file) && !isListed(forkDoc, file)) problems.push(`${file}: not listed in docs/fork.md`);
    if (status !== "A") problems.push(...unmarked(file, git("diff", "-U0", "--no-color", "--no-ext-diff", base, "--", file)));
  }
  return problems;
}

/** Prints how far behind we are and what a sync to the newest release would hit. */
function status(root) {
  const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }).trim();
  execFileSync("git", ["fetch", "--quiet", "--tags", "upstream"], { cwd: root, stdio: "inherit" });
  const base = syncedCommit(readFileSync(join(root, "docs/fork.md"), "utf8"));
  // Only releases that contain what we have and that `main` contains.
  const target = git("tag", "--contains", base, "--merged", "upstream/main", "--sort=-v:refname").split("\n").find((tag) => STABLE_TAG.test(tag));
  const count = target ? Number(git("rev-list", "--no-merges", "--count", `${base}..${target}`)) : 0;
  if (!target || count === 0) {
    console.log("Up to date with upstream's newest release.");
    return;
  }
  console.log(`Upstream ${target} is ${count} commits ahead of ${base.slice(0, 8)}.`);
  // 0 merges clean, 1 has conflicts, anything else is git failing.
  const dry = spawnSync("git", ["merge-tree", "--write-tree", "--name-only", "--no-messages", "HEAD", target], { cwd: root, encoding: "utf8" });
  if (dry.status !== 0 && dry.status !== 1) throw new Error(`git merge-tree failed: ${dry.stderr}`);
  const conflicts = dry.stdout.trim().split("\n").slice(1);
  console.log(conflicts.length === 0 ? "It merges without conflicts." : `Conflicts:\n${conflicts.map((file) => `  ${file}`).join("\n")}`);
  console.log("Sync with /fork-sync.");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
  const command = process.argv[2];
  if (command === "status") status(root);
  else if (command === "check") {
    const problems = check(root);
    for (const problem of problems) console.error(problem);
    if (problems.length > 0) process.exitCode = 1;
    else console.log("Every divergence from upstream is marked and listed.");
  } else {
    console.error("usage: node scripts/fork/upstream.mjs status|check");
    process.exitCode = 2;
  }
}
