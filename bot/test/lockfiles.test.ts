import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";
import { docsFile, gateFile } from "../src/lockfiles.ts";

const fixtures = JSON.parse(
  readFileSync(new URL("./fixtures/lock-files.json", import.meta.url), "utf8"),
);
const PATH = /^soothfast\.lock\.d\/(gate|docs)\/[A-Za-z0-9._%@-]+$/;

test("every docs fixture is reproduced", () => {
  for (const { path, content, ...entry } of fixtures.docs) {
    assert.deepEqual(docsFile(entry), { path, content }, entry.item);
    assert.match(path, PATH);
  }
});

test("every gate fixture is reproduced", async () => {
  for (const {
    path,
    content,
    accepted_unix,
    text,
    ...entry
  } of fixtures.gate) {
    const made = await gateFile(entry, { accepted_unix, text });
    assert.deepEqual(made, { path, content }, entry.item);
    assert.match(path, PATH);
  }
});

test("a gate record sorts its keys and is named by its content", async () => {
  const { path, content } = await gateFile(
    {
      item: "pkg::Wrapper<T, U>::get",
      base_fingerprint: "",
      head_fingerprint: "",
      metrics: { z: 1, a: 2 },
      reference: {},
      supersedes: [],
    },
    { accepted_unix: 1, text: "why" },
  );
  const record = JSON.parse(content);
  assert.deepEqual(Object.keys(record.metrics), ["a", "z"]);
  assert.deepEqual(Object.keys(record), [...Object.keys(record)].sort());
  const hash = createHash("sha256").update(content).digest("hex").slice(0, 16);
  assert.equal(path, `soothfast.lock.d/gate/pkg.Wrapper.T.U.get@${hash}.json`);
  assert.ok(content.endsWith("}\n"));
});

test("a long docs name is cut outside an encoded byte", () => {
  const cut = (before: number) =>
    docsFile({
      item: `${"a".repeat(before)}/${"b".repeat(20)}`,
      fingerprint: "00",
    });
  const stem = (path: string) => path.split("/")[2].split("@")[0];
  assert.equal(stem(cut(149).path), "a".repeat(149));
  assert.equal(stem(cut(148).path), "a".repeat(148));
  assert.equal(stem(cut(147).path), `${"a".repeat(147)}%2F`);
  assert.equal(cut(149).content, `2 00 ${"a".repeat(149)}/${"b".repeat(20)}\n`);
});
