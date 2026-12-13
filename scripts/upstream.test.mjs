import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  mkdtempSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

test("sync refuses dirty state, stops on conflicts and resumes at MERGE_HEAD", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "cc-switch-sync-"));
  t.after(() => rmSync(cwd, { force: true, recursive: true }));
  const exec = (cmd, ...args) =>
    execFileSync(cmd, args, { cwd, encoding: "utf8", stdio: "pipe" }).trim();
  const git = (...args) => exec("git", ...args);
  const sync = (...args) =>
    exec(
      process.execPath,
      fileURLToPath(new URL("upstream.mjs", import.meta.url)),
      ...args,
    );
  const write = (file, body) => {
    mkdirSync(dirname(join(cwd, file)), { recursive: true });
    writeFileSync(join(cwd, file), body);
  };
  const read = (file) => readFileSync(join(cwd, file), "utf8");
  const commit = () => {
    git("add", ".");
    git("commit", "-qm", "fixture");
    return git("rev-parse", "HEAD");
  };
  git("init", "-q", "-b", "main");
  git("config", "user.name", "Tests");
  git("config", "user.email", "test@example.org");
  git("config", "commit.gpgsign", "false");
  write("conflict", "initial");
  const base = commit();
  git("tag", "v1.0.0", base);
  const remote = mkdtempSync(join(tmpdir(), "cc-switch-source-"));
  t.after(() => rmSync(remote, { recursive: true, force: true }));
  git("clone", "-q", cwd, remote);
  git("remote", "add", "upstream", remote);
  const upstream = (...args) =>
    git(
      "-C",
      remote,
      "-c",
      "user.name=Tests",
      "-c",
      "user.email=test@example.org",
      "-c",
      "commit.gpgsign=false",
      ...args,
    );
  writeFileSync(join(remote, "conflict"), "remote");
  upstream("commit", "-qam", "upstream");
  const tip = upstream("rev-parse", "HEAD");
  write(
    "docs/upstream.lock",
    'upstream_repository = "farion1231/cc-switch"\nupstream_tag = "v1.0.0"\nupstream_commit = "' +
      base +
      '"\nlast_merged_tag = "v1.0.0"\nlast_merged_commit = "' +
      base +
      '"\nresolved_at = "2026-01-01"\n',
  );
  for (const file of [
    "Dockerfile",
    ".dockerignore",
    "src-tauri/src/web/mod.rs",
    ".github/workflows/release-server.yml",
    ".github/workflows/ci.yml",
  ])
    write(file, "docs/upstream.lock\n");
  for (const file of ["package.json", "src-tauri/tauri.conf.json"])
    write(file, '{"version":"1.0.0"}');
  write("src-tauri/Cargo.toml", 'version = "1.0.0"\n');
  write("src-tauri/Cargo.lock", 'name = "cc-switch"\nversion = "1.0.0"\n');
  write(
    "docs/web-mode-zh.md",
    "当前对标基线 old，见 (upstream.lock)\nWeb 共支持 3 个应用\n",
  );
  write("README.md", "[![cc-switch v1.0.0]]\n等 3 个应用\n");
  write("README_EN.md", "[![cc-switch v1.0.0]]\nacross 3 applications\n");
  write("src/web-shims/app-support.json", '{"one":{}}');
  write("conflict", "local");
  const head = commit();
  write("conflict", "dirty");
  assert.throws(() => sync("sync"), /clean main/);
  write("conflict", "local");
  assert.throws(() => sync("sync"));
  assert.equal(git("rev-parse", "MERGE_HEAD"), tip);
  assert.throws(() => sync("sync", "--continue"), /Resolve and stage/);
  write("conflict", "resolved");
  git("add", "conflict");
  sync("sync", "--continue");
  assert.equal(git("rev-parse", "HEAD"), head);
  assert.ok(read("docs/upstream.lock").includes(tip));
  assert.ok(read("README.md").includes("等 1 个应用"));
  sync("verify");
  write("package.json", '{"version":"1.1.0"}');
  assert.throws(() => sync("metadata"), /package.json/);
});
