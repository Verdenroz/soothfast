import { utf8 } from "./encoding.ts";
import type { DocsEntry, GateEntry } from "./proposal.ts";

export interface LockFile {
  path: string;
  content: string;
}

export interface Justification {
  accepted_unix: number;
  text: string;
}

const SLUG_MAX = 100;
// An encoded item over this many bytes is cut, and its file's content names it.
const NAME_MAX = 150;

const hex = (bytes: Uint8Array) =>
  Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");

export async function sha256(content: string | Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    typeof content === "string" ? utf8(content) : content,
  );
  return hex(new Uint8Array(digest));
}

const sorted = (values: Record<string, number>) =>
  Object.fromEntries(
    Object.entries(values).sort(([a], [b]) => (a < b ? -1 : 1)),
  );

/** The accept record of one bench, `soothfast.lock.d/gate/`. */
export async function gateFile(
  entry: GateEntry,
  justification: Justification,
): Promise<LockFile> {
  const record = {
    base_fingerprint: entry.base_fingerprint,
    head_fingerprint: entry.head_fingerprint,
    item: entry.item,
    justifications: [
      {
        accepted_unix: justification.accepted_unix,
        text: justification.text,
      },
    ],
    metrics: sorted(entry.metrics),
    reference: sorted(entry.reference),
    supersedes: entry.supersedes,
    version: 1,
  };
  const content = `${JSON.stringify(record, null, 2)}\n`;
  const slug = entry.item
    .split(/[^A-Za-z0-9_-]+/)
    .filter(Boolean)
    .join(".")
    .slice(0, SLUG_MAX);
  const hash = (await sha256(content)).slice(0, 16);
  return { path: `soothfast.lock.d/gate/${slug}@${hash}.json`, content };
}

function fnv1a(bytes: Uint8Array): string {
  let hash = 0xcbf29ce484222325n;
  for (const byte of bytes)
    hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
  return hash.toString(16).padStart(16, "0");
}

const encodePart = (part: string) =>
  Array.from(utf8(part), (b) => {
    const char = String.fromCharCode(b);
    return /[A-Za-z0-9_-]/.test(char)
      ? char
      : `%${b.toString(16).toUpperCase().padStart(2, "0")}`;
  }).join("");

/** The lock of one docs bind, `soothfast.lock.d/docs/`. */
export function docsFile({
  item,
  fingerprint,
}: Pick<DocsEntry, "item" | "fingerprint">): LockFile {
  const encoded = item.split("::").map(encodePart).join(".");
  const hash = fnv1a(utf8(item));
  const long = encoded.length > NAME_MAX;
  // A %XX that the cut would split goes whole.
  const name = long
    ? `${encoded.slice(0, NAME_MAX).replace(/%[0-9A-F]?$/, "")}@${hash}`
    : `${encoded}@${hash.slice(8)}`;
  return {
    path: `soothfast.lock.d/docs/${name}`,
    content: long ? `2 ${fingerprint} ${item}\n` : `2 ${fingerprint}\n`,
  };
}
