import assert from "node:assert/strict";
import test from "node:test";
import { Refusal } from "../src/replies.ts";
import { readCapped, readOnlyEntry } from "../src/zip.ts";
import { zip } from "./zips.ts";

const NAME = "proposal.json";
const CAP = 1024;
const read = (bytes: Uint8Array) => readOnlyEntry(bytes, NAME, CAP);
const text = async (bytes: Uint8Array) =>
  new TextDecoder().decode(await read(bytes));
const refused = (bytes: Uint8Array, pattern: RegExp) =>
  assert.rejects(read(bytes), (e) => {
    assert.ok(e instanceof Refusal);
    assert.match(e.message, pattern);
    return true;
  });

test("the one deflated or stored entry is read", async () => {
  const data = '{"a":1}';
  assert.equal(await text(zip([{ name: NAME, data }])), data);
  assert.equal(await text(zip([{ name: NAME, data, stored: true }])), data);
});

test("any other name is refused", async () => {
  for (const name of ["other.json", "../proposal.json", "a/proposal.json"])
    await refused(zip([{ name, data: "{}" }]), /only proposal\.json/);
});

test("two entries are refused, whatever the count claims", async () => {
  const two = [
    { name: NAME, data: "{}" },
    { name: "b", data: "{}" },
  ];
  await refused(zip(two), /only proposal\.json/);
  await refused(zip(two, 1), /only proposal\.json/);
  await refused(zip([]), /only proposal\.json/);
});

test("inflated bytes are capped, not the declared size", async () => {
  const data = new Uint8Array(1_000_000);
  await refused(zip([{ name: NAME, data, declaredSize: 2 }]), /too large/);
  await refused(
    zip([{ name: NAME, data: new Uint8Array(CAP + 1), stored: true }]),
    /too large/,
  );
});

test("bytes that are not a zip are refused", async () => {
  await refused(new Uint8Array(0), /not a zip/);
  await refused(new Uint8Array(100), /not a zip/);
  const whole = zip([{ name: NAME, data: "{}" }]);
  await refused(whole.slice(0, whole.length - 5), /not a zip/);
});

test("a damaged entry is refused", async () => {
  const bytes = zip([{ name: NAME, data: "x".repeat(100) }]);
  bytes.fill(0xff, 30 + NAME.length, 30 + NAME.length + 3);
  await refused(bytes, /not a zip/);
});

test("a stream is read up to its cap and no further", async () => {
  let pulled = 0;
  const endless = new ReadableStream<Uint8Array>({
    pull(controller) {
      pulled++;
      controller.enqueue(new Uint8Array(100));
    },
  });
  assert.equal(await readCapped(endless, 250), undefined);
  assert.ok(pulled < 6);
  const short = new Response("abc").body!;
  assert.equal((await readCapped(short, 3))?.length, 3);
});
