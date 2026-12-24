import type { Committed } from "./github.ts";
import type { LockFile } from "./lockfiles.ts";
import type { DocsEntry, GateEntry } from "./proposal.ts";

/** A reason to change nothing, with the untrusted text that goes with it. */
export class Refusal extends Error {
  detail?: string;
  constructor(message: string, detail?: string) {
    super(message);
    this.detail = detail;
  }
}

/** The entries of a proposal that a command names. */
export interface Accepted {
  gate: GateEntry[];
  docs: DocsEntry[];
}

// GitHub's limit is 65536 characters.
const COMMENT_MAX = 60_000;
const CLIP = 20_000;

const clean = (text: string) => text.replace(/(?![\n\t])\p{Cc}/gu, "");

// A commit message has no code fence to keep an @ from mentioning someone.
const unmention = (text: string) => clean(text).replace(/@(?=\w)/g, "@\u200b");

export function fence(text: string): string {
  const body = clean(text);
  const runs = (body.match(/`+/g) ?? []).map((run) => run.length + 1);
  const ticks = "`".repeat(runs.reduce((a, b) => Math.max(a, b), 3));
  return `${ticks}\n${body}\n${ticks}`;
}

function clip(text: string): string {
  if (text.length <= CLIP) return text;
  const kept = text.slice(0, text.lastIndexOf("\n", CLIP) + 1);
  const left = text.slice(kept.length).split("\n").length;
  return `${kept}... and ${left} more lines`;
}

export const short = (sha: string) => sha.slice(0, 12);

export const refusalText = ({ message, detail }: Refusal) =>
  [`${message} Nothing was changed.`, detail && fence(clip(detail))]
    .filter(Boolean)
    .join("\n\n");

const count = (n: number, one: string) =>
  n === 0 ? [] : [`${n} ${one}${n === 1 ? "" : "s"}`];

export function commitMessage(
  { gate, docs }: Accepted,
  reason: string,
  login: string,
) {
  const parts = [
    ...count(gate.length, "regression"),
    ...count(docs.length, "docs bind"),
  ];
  const items = [
    ...gate.map((e) => `- gate ${e.item}`),
    ...docs.map((e) => `- docs ${e.item}`),
  ];
  return {
    headline: `chore: accept ${parts.join(" and ")}`,
    body: [
      unmention(items.join("\n")),
      `Reason: ${unmention(reason)}`,
      `Accepted by ${login}.`,
    ].join("\n\n"),
  };
}

export function successText(
  { oid, url }: Committed,
  { gate, docs }: Accepted,
): string {
  const lines = [
    ...gate.flatMap((e) => [
      `gate ${e.item}`,
      ...Object.entries(e.metrics).map(
        ([name, value]) =>
          `  ${name}: ${e.reference[name] ?? "new"} -> ${value}`,
      ),
    ]),
    ...docs.flatMap((e) => [`docs ${e.item}`, ...e.at.map((at) => `  ${at}`)]),
  ];
  return `Committed as [\`${oid.slice(0, 7)}\`](${url}).\n\n${fence(clip(lines.join("\n")))}`;
}

export function byHandText(
  why: string,
  files: LockFile[],
  detail?: string,
): string {
  const head = [
    `${why}, so nothing was committed.`,
    ...(detail ? [fence(clip(detail))] : []),
  ];
  const listed = files.flatMap(({ path, content }) => [
    `\`${path}\``,
    fence(content.replace(/\n$/, "")),
  ]);
  const full = [...head, "Add these files to the branch:", ...listed].join(
    "\n\n",
  );
  if (full.length <= COMMENT_MAX) return full;
  return [
    ...head,
    "The files do not fit in a comment. Run `cargo soothfast gate accept` or `cargo soothfast docs accept` on the branch and push.",
  ].join("\n\n");
}

export function offerText(command: string, docs: string[]): string {
  const offer = ["Post this as a new comment with a reason:", fence(command)];
  if (docs.length === 0) return offer.join("\n\n");
  return [
    ...offer,
    "Add each of these lines above `reason:` once its prose is re-read:",
    fence(docs.join("\n")),
  ].join("\n\n");
}
