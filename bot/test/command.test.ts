import assert from "node:assert/strict";
import test from "node:test";
import { isAccept, isItem, parseCommand } from "../src/command.ts";

const HEAD = "0123456789ab";
const SUM = "a".repeat(32);
const header = `/soothfast accept ${HEAD} ${SUM}`;
const command = (...lines: string[]) => [header, ...lines].join("\n");

const problem = (body: string) => {
  const parsed = parseCommand(body);
  assert.equal(parsed.kind, "malformed", body);
  return parsed.kind === "malformed" ? parsed.problem : "";
};

test("only a first line of /soothfast accept is a command", () => {
  for (const body of [
    "/soothfast accept",
    "  \n/soothfast accept  \n",
    "/soothfast accept 0123456",
    "/soothfast accept\ngate a",
  ])
    assert.ok(isAccept(body), body);
  for (const body of [
    "/soothfast accepted",
    "please /soothfast accept",
    "hello\n/soothfast accept",
    "/soothfast",
    "> /soothfast accept",
  ])
    assert.ok(!isAccept(body), body);
});

test("a full command parses, items in any order", () => {
  const body = command(
    "",
    "docs pkg::item",
    "gate demo::Wrapper<T, U>::get  ",
    "",
    "gate pkg::bench",
    "reason:   the new path is correct",
    "gate not::an_item",
    "",
    "second paragraph  ",
  );
  assert.deepEqual(parseCommand(body.replaceAll("\n", "\r\n")), {
    kind: "accept",
    head: HEAD,
    checksum: SUM,
    gate: ["demo::Wrapper<T, U>::get", "pkg::bench"],
    docs: ["pkg::item"],
    reason: "the new path is correct\ngate not::an_item\n\nsecond paragraph",
  });
});

test("a header without a commit and checksum is bare", () => {
  assert.deepEqual(parseCommand("/soothfast accept"), { kind: "bare" });
  assert.deepEqual(parseCommand("/soothfast accept\ngate a\nreason: b"), {
    kind: "bare",
  });
});

test("a malformed header is reported on line 1", () => {
  for (const first of [
    "/soothfast accept 0123456",
    `/soothfast accept 012345 ${SUM}`,
    `/soothfast accept ${HEAD} ${"a".repeat(31)}`,
    `/soothfast accept ${HEAD} ${SUM} now`,
    `/soothfast accept HEAD ${SUM}`,
  ])
    assert.match(problem(`${first}\ngate a\nreason: b`), /line 1/i);
});

test("a bad line is named by its number and never quoted", () => {
  const text = problem(command("gate a", "gates @octocat", "reason: b"));
  assert.match(text, /line 3/i);
  assert.ok(!text.includes("octocat"));
  assert.match(problem(command("gate a`b", "reason: b")), /line 2/i);
  assert.match(problem(command("gate a", "gate a", "reason: b")), /line 3/i);
});

test("items and a reason are both required", () => {
  assert.match(problem(command("gate a")), /reason/);
  assert.match(problem(command("gate a", "reason:  ")), /reason/);
  assert.match(
    problem(command("gate a", `reason: ${"x".repeat(2001)}`)),
    /2000/,
  );
  assert.match(problem(command("reason: b")), /gate|docs/);
  assert.match(problem(command("gate a", "x".repeat(70_000))), /65536/);
});

test("an item is bounded, printable and trimmed", () => {
  assert.ok(isItem("a"));
  assert.ok(isItem("é".repeat(500)));
  assert.ok(isItem("demo::Wrapper<T, U>::get"));
  for (const bad of ["", "a".repeat(501), " a", "a ", "a`b", "a\tb", "a\ud800"])
    assert.ok(!isItem(bad), JSON.stringify(bad));
});
