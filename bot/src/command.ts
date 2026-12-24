export const COMMAND_MAX = 65536;
const REASON_MAX = 2000;
const ITEM_MAX = 500;
const PREFIX = /^\/soothfast accept(?=\s|$)/;
const HEAD = /^[0-9a-f]{7,40}$/;
const CHECKSUM = /^[0-9a-f]{32}$/;

export interface Accept {
  head: string;
  checksum: string;
  gate: string[];
  docs: string[];
  reason: string;
}

export type Command =
  | { kind: "bare" }
  | ({ kind: "accept" } & Accept)
  | { kind: "malformed"; problem: string };

export const isAccept = (body: string) => PREFIX.test(body.trim());

export function isItem(item: string): boolean {
  const length = [...item].length;
  return (
    length >= 1 &&
    length <= ITEM_MAX &&
    item.trim() === item &&
    !/[\p{Cc}\p{Cs}\p{Zl}\p{Zp}`]/u.test(item)
  );
}

const malformed = (problem: string): Command => ({
  kind: "malformed",
  problem,
});

/** The whole comment as a command. A problem never quotes the comment. */
export function parseCommand(body: string): Command {
  if (body.length > COMMAND_MAX)
    return malformed(`The comment is over ${COMMAND_MAX} characters`);
  const lines = body.trim().split(/\r?\n/);
  const words = lines[0].trim().split(/\s+/).slice(2);
  if (words.length === 0) return { kind: "bare" };
  const [head, checksum] = words;
  if (words.length !== 2 || !HEAD.test(head) || !CHECKSUM.test(checksum))
    return malformed(
      "Line 1 is not `/soothfast accept <commit, 7 to 40 hex> <checksum, 32 hex>`",
    );
  const at = lines.findIndex((line) => line.startsWith("reason:"));
  if (at < 0) return malformed("There is no `reason:` line");
  const reason = [lines[at].slice("reason:".length), ...lines.slice(at + 1)]
    .join("\n")
    .trim();
  if (!reason) return malformed("The reason is empty");
  if ([...reason].length > REASON_MAX)
    return malformed(`The reason is over ${REASON_MAX} characters`);
  return withItems(lines.slice(1, at), { head, checksum, reason });
}

function withItems(
  lines: string[],
  rest: Pick<Accept, "head" | "checksum" | "reason">,
): Command {
  const items = { gate: new Set<string>(), docs: new Set<string>() };
  for (const [index, line] of lines.entries()) {
    if (!line.trim()) continue;
    const number = index + 2;
    const match = /^(gate|docs)\s+(.*)$/.exec(line.trim());
    if (!match || !isItem(match[2]))
      return malformed(`Line ${number} is not a gate, docs or reason line`);
    const set = items[match[1] as keyof typeof items];
    if (set.has(match[2])) return malformed(`Line ${number} repeats an item`);
    set.add(match[2]);
  }
  const gate = [...items.gate];
  const docs = [...items.docs];
  if (gate.length + docs.length === 0)
    return malformed("There is no `gate` or `docs` line");
  return { kind: "accept", gate, docs, ...rest };
}

const BLOCK = /<!-- soothfast-accept -->([\s\S]*?)<!-- \/soothfast-accept -->/;
const FENCED = /^```text\n([\s\S]*?)^```$/m;

/**
 * The command a verdict comment offers for `head`: its first accept block's
 * fenced command, and the docs lines listed beside it.
 */
export function offeredCommand(verdict: string, head: string) {
  const block = BLOCK.exec(verdict.replace(/\r\n/g, "\n"))?.[1];
  const fenced = block ? FENCED.exec(block) : null;
  if (!block || !fenced || !isAccept(fenced[1])) return undefined;
  const lines = fenced[1].trimEnd().split("\n");
  const kept = lines.filter((line) => !line.startsWith("reason:"));
  const docs = block
    .replace(fenced[0], "")
    .split("\n")
    .filter((line) => /^docs \S/.test(line) && !kept.includes(line));
  const parsed = parseCommand([...kept, ...docs, "reason: x"].join("\n"));
  return parsed.kind === "accept" && head.startsWith(parsed.head)
    ? { command: lines.join("\n"), docs, checksum: parsed.checksum }
    : undefined;
}
