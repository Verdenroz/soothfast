import { isItem } from "./command.ts";
import { Refusal } from "./replies.ts";

export interface GateEntry {
  item: string;
  base_fingerprint: string;
  head_fingerprint: string;
  metrics: Record<string, number>;
  reference: Record<string, number>;
  supersedes: string[];
}

export interface DocsEntry {
  item: string;
  fingerprint: string;
  at: string[];
}

export interface Proposal {
  version: 1;
  pull_request: number;
  head: string;
  gate: GateEntry[];
  docs: DocsEntry[];
}

const ENTRIES_MAX = 800;
const SUPERSEDES_MAX = 100;

type Check = (value: unknown) => boolean;

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const matches =
  (pattern: RegExp): Check =>
  (value) =>
    typeof value === "string" && pattern.test(value);

const list =
  (check: Check): Check =>
  (value) =>
    Array.isArray(value) && value.every(check);

// Exactly these keys, so that nothing unread travels in a proposal.
const shape =
  (fields: Record<string, Check>): Check =>
  (value) =>
    isObject(value) &&
    Object.keys(value).length === Object.keys(fields).length &&
    Object.entries(fields).every(
      ([key, check]) => Object.hasOwn(value, key) && check(value[key]),
    );

const item: Check = (value) => typeof value === "string" && isItem(value);

const numbers: Check = (value) =>
  isObject(value) &&
  Object.entries(value).every(
    ([name, n]) =>
      /^[a-z0-9_]{1,40}$/.test(name) &&
      Number.isFinite(n) &&
      (n as number) >= 0,
  );

const gateShape = shape({
  item,
  base_fingerprint: matches(/^[0-9a-f]{0,16}$/),
  head_fingerprint: matches(/^[0-9a-f]{0,16}$/),
  metrics: numbers,
  reference: numbers,
  supersedes: list(matches(/^[A-Za-z0-9._-]{0,120}@[0-9a-fA-F]{16}\.json$/)),
});

// The verdict shows a writer one row per metric, beside its reference.
const gateEntry: Check = (value) => {
  if (!gateShape(value)) return false;
  const { metrics, reference, supersedes } = value as GateEntry;
  const names = Object.keys(metrics);
  return (
    names.length > 0 &&
    names.length === Object.keys(reference).length &&
    names.every((name) => Object.hasOwn(reference, name)) &&
    supersedes.length <= SUPERSEDES_MAX
  );
};

const docsEntry = shape({
  item,
  fingerprint: matches(/^[0-9a-f]{16}$/),
  at: list((value) => typeof value === "string"),
});

const proposal = shape({
  version: (value) => value === 1,
  pull_request: (value) => Number.isSafeInteger(value) && (value as number) > 0,
  head: matches(/^[0-9a-f]{40}$/),
  gate: list(gateEntry),
  docs: list(docsEntry),
});

export function parseProposal(bytes: Uint8Array): Proposal {
  let parsed: unknown;
  try {
    parsed = JSON.parse(
      new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(bytes),
    );
  } catch {
    throw new Refusal("The proposal is not UTF-8 JSON.");
  }
  if (!proposal(parsed))
    throw new Refusal("The proposal does not match the schema.");
  const found = parsed as Proposal;
  if (found.gate.length + found.docs.length > ENTRIES_MAX)
    throw new Refusal(`The proposal has over ${ENTRIES_MAX} entries.`);
  for (const entries of [found.gate, found.docs])
    if (new Set(entries.map((e) => e.item)).size !== entries.length)
      throw new Refusal("The proposal lists an item twice.");
  return found;
}
