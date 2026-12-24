import assert from "node:assert/strict";
import test from "node:test";
import { parseProposal } from "../src/proposal.ts";

const gate = {
  item: "pkg::bench",
  base_fingerprint: "",
  head_fingerprint: "00ff00ff00ff00ff",
  metrics: { instructions: 412345.0 },
  reference: { instructions: 288000.0 },
  supersedes: ["pkg.bench@0123456789abcdef.json"],
};
const docs = {
  item: "pkg::item",
  fingerprint: "0123456789abcdef",
  at: ["docs/x.md:12"],
};
const proposal = {
  version: 1,
  pull_request: 12,
  head: "0".repeat(40),
  gate: [gate],
  docs: [docs],
};

const bytes = (value: unknown) =>
  new TextEncoder().encode(JSON.stringify(value));
const refused = (value: unknown, pattern = /proposal/) =>
  assert.throws(() => parseProposal(bytes(value)), pattern);

test("a well-formed proposal parses", () => {
  assert.deepEqual(parseProposal(bytes(proposal)), proposal);
});

test("unknown and missing keys are refused at every level", () => {
  refused({ ...proposal, extra: 1 });
  refused({ ...proposal, gate: [{ ...gate, path: "../x" }] });
  refused({ ...proposal, docs: [{ ...docs, path: "../x" }] });
  const { at, ...short } = docs;
  refused({ ...proposal, docs: [short] });
  refused({ ...proposal, version: 2 });
  refused([proposal]);
  refused(null);
});

test("values out of shape are refused", () => {
  const bad = [
    { item: "a`b" },
    { item: " a" },
    { base_fingerprint: "0".repeat(17) },
    { head_fingerprint: "XY" },
    { metrics: { "Bad Name": 1 } },
    { metrics: { instructions: -1 } },
    { metrics: { instructions: "1" } },
    { metrics: [1] },
    { reference: { ["a".repeat(41)]: 1 } },
    { supersedes: ["../a@0123456789abcdef.json"] },
    { supersedes: ["a.json"] },
    { supersedes: ["any words@0123456789abcdef.json"] },
    { supersedes: Array(101).fill("a@0123456789abcdef.json") },
    { metrics: {}, reference: {} },
    { reference: {} },
    { reference: { allocs: 1 } },
    { item: "a\u2028b" },
  ];
  for (const patch of bad)
    refused({ ...proposal, gate: [{ ...gate, ...patch }] });
  refused({ ...proposal, docs: [{ ...docs, fingerprint: "00ff" }] });
  refused({ ...proposal, docs: [{ ...docs, at: [1] }] });
  refused({ ...proposal, head: "0".repeat(39) });
  refused({ ...proposal, pull_request: 0 });
});

test("an infinite number is refused", () => {
  const text = JSON.stringify(proposal).replace("412345", "1e999");
  assert.throws(() => parseProposal(new TextEncoder().encode(text)));
});

test("an item listed twice is refused", () => {
  refused({ ...proposal, gate: [gate, gate] }, /twice/);
  refused({ ...proposal, docs: [docs, docs] }, /twice/);
});

test("more than 800 entries are refused", () => {
  const many = Array.from({ length: 801 }, (_, i) => ({
    ...docs,
    item: `a::${i}`,
  }));
  refused({ ...proposal, gate: [], docs: many }, /800/);
});

test("bytes that are not UTF-8 JSON are refused", () => {
  assert.throws(() => parseProposal(Uint8Array.of(0xff)), /UTF-8 JSON/);
  assert.throws(
    () => parseProposal(new TextEncoder().encode("{")),
    /UTF-8 JSON/,
  );
});
