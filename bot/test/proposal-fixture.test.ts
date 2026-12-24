import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { parseProposal } from "../src/proposal.ts";

// cargo-soothfast's tests write these bytes.
test("a proposal the CLI writes parses", () => {
  const bytes = readFileSync(
    new URL("./fixtures/proposal.json", import.meta.url),
  );
  const found = parseProposal(bytes);
  assert.equal(found.gate[0].item, "pkg::bench");
  assert.equal(found.docs[0].item, "demo::Wrapper<T, U>::get");
});
