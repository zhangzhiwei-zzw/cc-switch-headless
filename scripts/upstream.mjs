import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { strict as assert } from "node:assert";

const read = (path) => readFileSync(path, "utf8");
const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();
const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "inherit" });
const lockPath = "docs/upstream.lock";
const upstream = "refs/remotes/upstream/main";
const repo = "farion1231/cc-switch";
const version = () => JSON.parse(read("package.json")).version;
const apps = () =>
  Object.keys(JSON.parse(read("src/web-shims/app-support.json"))).length;
const mergeInProgress = () =>
  existsSync(git("rev-parse", "--git-path", "MERGE_HEAD"));
const ancestor = (a, b) => git("merge-base", "--is-ancestor", a, b);
const sha = /^[0-9a-f]{40}$/;

function baseline() {
  const fields = Object.fromEntries(
    [...read(lockPath).matchAll(/^(\w+) = "([^"]+)"\r?$/gm)].map(
      ([, key, value]) => [key, value],
    ),
  );
  assert.equal(fields.upstream_repository, repo);
  assert.match(fields.upstream_tag, /^v\d+\.\d+\.\d+$/);
  assert.equal(fields.last_merged_tag, fields.upstream_tag);
  assert.match(fields.upstream_commit, sha);
  assert.match(fields.last_merged_commit, sha);
  assert.match(fields.resolved_at, /^\d{4}-\d\d-\d\d$/);
  return fields;
}

function metadata(tag, tip, write) {
  const count = apps();
  const files = new Map();
  function edit(path, pattern, replacement) {
    const text = files.get(path) ?? read(path);
    assert.match(text, pattern, path + " missing expected field");
    files.set(path, text.replace(pattern, replacement));
  }
  for (const file of ["README.md", "README_EN.md"]) {
    edit(file, /^\[!\[.*cc-switch v.*$/m, (line) =>
      line.replace(/v\d+\.\d+\.\d+/g, tag),
    );
  }
  edit("README.md", /等 \d+ 个应用/, "等 " + count + " 个应用");
  edit(
    "README_EN.md",
    /across \d+ applications/,
    "across " + count + " applications",
  );
  edit(
    "docs/web-mode-zh.md",
    /当前对标基线 .+，见/,
    "当前对标基线 **" +
      tag +
      "**（已合并至上游 `" +
      tip.slice(0, 9) +
      "`），见",
  );
  edit(
    "docs/web-mode-zh.md",
    /Web 共支持 \d+ 个应用/,
    "Web 共支持 " + count + " 个应用",
  );
  for (const [path, text] of files) {
    if (text === read(path)) continue;
    if (!write) throw new Error("Stale metadata in " + path);
    writeFileSync(path, text);
  }
}

function versions(tag) {
  assert.equal("v" + version(), tag, "package.json");
  assert.equal(
    JSON.parse(read("src-tauri/tauri.conf.json")).version,
    version(),
    "tauri.conf.json",
  );
  assert.equal(
    read("src-tauri/Cargo.toml").match(/^version = "([^"]+)"/m)?.[1],
    version(),
    "Cargo.toml",
  );
  assert.equal(
    read("src-tauri/Cargo.lock").match(
      /^name = "cc-switch"\r?\nversion = "([^"]+)"/m,
    )?.[1],
    version(),
    "Cargo.lock",
  );
}

function verify(history) {
  const lock = baseline();
  assert.ok(read("docs/web-mode-zh.md").includes("(upstream.lock)"));
  versions(lock.upstream_tag);
  metadata(lock.upstream_tag, lock.last_merged_commit, false);
  for (const path of [
    "Dockerfile",
    ".dockerignore",
    "src-tauri/src/web/mod.rs",
    ".github/workflows/release-server.yml",
    ".github/workflows/ci.yml",
  ]) {
    assert.ok(
      read(path).includes(lockPath),
      path + " must reference " + lockPath,
    );
  }
  if (history) {
    assert.equal(
      git("rev-parse", "refs/tags/" + lock.upstream_tag + "^{}"),
      lock.upstream_commit,
    );
    ancestor(lock.upstream_commit, lock.last_merged_commit);
    ancestor(
      lock.last_merged_commit,
      mergeInProgress() ? "MERGE_HEAD" : "HEAD",
    );
    assert.equal(
      git("diff", "--name-only", "--diff-filter=U"),
      "",
      "Resolve merge conflicts first",
    );
    git("diff", "--check", "HEAD");
  }
  console.log(
    "Baseline OK",
    lock.upstream_tag,
    lock.last_merged_commit,
    apps(),
    "apps",
  );
}

function sync(resume) {
  const old = baseline();
  assert.equal(git("branch", "--show-current"), "main");
  if (!resume) {
    assert.ok(
      !mergeInProgress() && !git("status", "--porcelain"),
      "Start on a clean main branch",
    );
    run("git", "fetch", "--tags", "upstream", "main");
    ancestor(old.last_merged_commit, upstream);
    if (!git("rev-list", "HEAD.." + upstream)) return verify(true);
    run("git", "diff", "--shortstat", "HEAD..." + upstream);
    console.log(
      "If Git reports conflicts, resolve and stage them, then run pnpm upstream:sync --continue",
    );
    run("git", "merge", "--no-commit", "--no-ff", upstream);
  }
  assert.ok(mergeInProgress(), "No pending merge");
  assert.equal(
    git("diff", "--name-only", "--diff-filter=U"),
    "",
    "Resolve and stage conflicts first",
  );
  const tip = git("rev-parse", "MERGE_HEAD");
  ancestor(old.last_merged_commit, tip);
  ancestor(tip, upstream);
  const tag = git("tag", "--merged", tip, "--sort=-version:refname")
    .split("\n")
    .find((t) => /^v\d+\.\d+\.\d+$/.test(t));
  assert.ok(tag, "Missing upstream release tag");
  versions(tag);
  const release = git("rev-parse", "refs/tags/" + tag + "^{}");
  const commits = git("rev-list", "--count", "HEAD.." + tip);
  const files = git("diff", "--name-only", "HEAD..." + tip)
    .split("\n")
    .filter(Boolean).length;
  metadata(tag, tip, true);
  const fields = {
    upstream_repository: repo,
    upstream_tag: tag,
    upstream_commit: release,
    resolved_at: new Date().toISOString().slice(0, 10),
    last_merged_commit: tip,
    last_merged_tag: tag,
  };
  writeFileSync(
    lockPath,
    Object.entries(fields)
      .map(([k, v]) => k + " = " + JSON.stringify(v) + "\n")
      .join(""),
  );
  verify(true);
  console.log(
    commits,
    "commits,",
    files,
    "files. Review changes, stage metadata and run pnpm upstream:verify before committing.",
  );
}

const [action, option, ...extra] = process.argv.slice(2);
assert.ok(
  !extra.length && (!option || (action === "sync" && option === "--continue")),
  "Unexpected arguments",
);
switch (action) {
  case "check":
    run("git", "fetch", "--tags", "upstream", "main");
    run("git", "log", "--oneline", "HEAD.." + upstream);
    run("git", "diff", "--shortstat", "HEAD..." + upstream);
    break;
  case "sync":
    sync(option === "--continue");
    break;
  case "metadata":
    verify(false);
    break;
  case "verify":
    verify(true);
    break;
  default:
    throw new Error("Expected check, sync, metadata or verify");
}
