// Tests of fetch.sh --verify on small made-up files in a temporary folder.
// Nothing is downloaded: every case runs with --verify, which never fetches.
// Needs bash and shasum or sha256sum; run with `npm test` in scripts/basemap.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "fetch.sh");
const sha = (b) => createHash("sha256").update(b).digest("hex");

const FILES = {
  "10m_cultural/ne_10m_admin_0_countries.cpg": Buffer.from("UTF-8"),
  "10m_physical/ne_10m_lakes.prj": Buffer.from("GEOGCS[made up]"),
};

/** A copy of fetch.sh with its own files.tsv, SHA256SUMS and source folder. */
function setup(t, { files = FILES, list } = {}) {
  const dir = mkdtempSync(path.join(tmpdir(), "basemap-fetch-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  copyFileSync(script, path.join(dir, "fetch.sh"));
  const entries = list ?? Object.entries(files).map(([p, b]) => [p, b.length]);
  writeFileSync(path.join(dir, "files.tsv"), entries.map(([p, n]) => `${p}\t${n}\n`).join(""));
  writeFileSync(
    path.join(dir, "SHA256SUMS"),
    Object.entries(files)
      .map(([p, b]) => `${sha(b)}  ${p}\n`)
      .join(""),
  );
  const source = path.join(dir, "source");
  for (const [p, b] of Object.entries(files)) {
    mkdirSync(path.dirname(path.join(source, p)), { recursive: true });
    writeFileSync(path.join(source, p), b);
  }
  return { dir, source };
}

function verify(dir, source) {
  return spawnSync("bash", [path.join(dir, "fetch.sh"), "--verify", "--dir", source], { encoding: "utf8" });
}

test("files that match pass", (t) => {
  const { dir, source } = setup(t);
  const r = verify(dir, source);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /all 2 files match/);
});

test("a changed byte fails the SHA-256 check and the file is kept", (t) => {
  const { dir, source } = setup(t);
  const p = path.join(source, "10m_physical/ne_10m_lakes.prj");
  writeFileSync(p, "GEOGCS[made uq]");
  const r = verify(dir, source);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /SHA-256 MISMATCH 10m_physical\/ne_10m_lakes.prj/);
  assert.match(r.stderr, /FAILED/);
  writeFileSync(p, "GEOGCS[made up]");
  assert.equal(verify(dir, source).status, 0);
});

test("a file of the wrong size fails", (t) => {
  const { dir, source } = setup(t);
  writeFileSync(path.join(source, "10m_cultural/ne_10m_admin_0_countries.cpg"), "UTF-8\n");
  const r = verify(dir, source);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /SIZE MISMATCH 10m_cultural\/ne_10m_admin_0_countries.cpg: expected 5 bytes, got 6/);
});

test("a missing file fails, and nothing is downloaded", (t) => {
  const { dir, source } = setup(t);
  unlinkSync(path.join(source, "10m_physical/ne_10m_lakes.prj"));
  const r = verify(dir, source);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /MISSING 10m_physical\/ne_10m_lakes.prj/);
  assert.doesNotMatch(r.stdout, /fetch: 10m_/);
});

test("a path that is not a Natural Earth 1:10m file is refused", (t) => {
  for (const bad of ["../escape.shp", "10m_cultural/../../x.shp", "10m_cultural/ne_10m_a.exe", "/etc/passwd"]) {
    const { dir, source } = setup(t, { list: [[bad, 1]] });
    const r = verify(dir, source);
    assert.equal(r.status, 1, bad);
    assert.match(r.stderr, /REFUSED/, bad);
  }
});

test("a listed file with no checksum is refused", (t) => {
  const { dir, source } = setup(t, {
    list: [...Object.entries(FILES).map(([p, b]) => [p, b.length]), ["10m_cultural/ne_10m_roads.shp", 1]],
  });
  const r = verify(dir, source);
  assert.equal(r.status, 1);
  assert.match(r.stderr, /REFUSED 10m_cultural\/ne_10m_roads.shp: no line in SHA256SUMS/);
});

test("an unknown argument prints the usage", () => {
  const r = spawnSync("bash", [script, "--download-everything"], { encoding: "utf8" });
  assert.equal(r.status, 2);
  assert.match(r.stderr, /usage: fetch.sh/);
});
