import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { accept } from "../src/accept.ts";
import { GitHubError, type Commit, type GitHubApi } from "../src/github.ts";
import { zip, type Entry } from "./zips.ts";

export const HEAD = "a".repeat(40);
export const MOVED = "b".repeat(40);
export const BOT = "soothfast-bot[bot]";

export const GATE = {
  item: "pkg::bench",
  base_fingerprint: "",
  head_fingerprint: "00ff00ff00ff00ff",
  metrics: { instructions: 412345 },
  reference: { instructions: 288000 },
  supersedes: [],
};
export const DOCS = {
  item: "pkg::item",
  fingerprint: "0123456789abcdef",
  at: ["docs/x.md:12"],
};

export const checksum = (text: string) =>
  createHash("sha256").update(text).digest("hex").slice(0, 32);

export const proposal = (patch: object = {}) =>
  JSON.stringify({
    version: 1,
    pull_request: 12,
    head: HEAD,
    gate: [GATE],
    docs: [DOCS],
    ...patch,
  });

export const command = (
  content = proposal(),
  items = ["gate pkg::bench", "docs pkg::item"],
) =>
  [
    `/soothfast accept ${HEAD.slice(0, 12)} ${checksum(content)}`,
    ...items,
    "reason: the new path is right",
  ].join("\n");

// The bot's verdict comment, offering `sum` for `head`.
export const offer = (sum: string, head = HEAD) => ({
  user: { login: BOT },
  body: [
    "<!-- soothfast-verdict -->",
    "<!-- soothfast-accept -->",
    "```text",
    `/soothfast accept ${head.slice(0, 12)} ${sum}`,
    "gate pkg::bench",
    "reason: ",
    "```",
    "<!-- /soothfast-accept -->",
  ].join("\n"),
});

export interface World {
  body?: string;
  permission?: string;
  toml?: string;
  lock?: string;
  content?: string;
  entries?: Entry[];
  zip?: Uint8Array;
  artifact?: object;
  artifacts?: object[];
  run?: object;
  pr?: object;
  head?: object;
  // The head the pull request reads as after a refused commit.
  movedTo?: string;
  comments?: object[];
  refuseMint?: (permissions: Record<string, string>) => boolean;
  fail?: Partial<Record<keyof GitHubApi, Error>>;
}

export async function play(world: World = {}) {
  const content = world.content ?? proposal();
  const bytes =
    world.zip ??
    zip(world.entries ?? [{ name: "proposal.json", data: content }]);
  const calls: string[] = [];
  const replies: string[] = [];
  const commits: (Commit & { token: string })[] = [];
  const minted: string[] = [];
  const revoked: string[] = [];
  let reads = 0;
  const pr = {
    state: "open",
    maintainer_can_modify: false,
    head: {
      sha: HEAD,
      ref: "feature",
      repo: { id: 42, full_name: "acme/widgets" },
      ...world.head,
    },
    base: { ref: "main", repo: { id: 42, full_name: "acme/widgets" } },
    ...world.pr,
  };
  const fake: Partial<Record<keyof GitHubApi, (...args: never[]) => unknown>> =
    {
      mintToken: (
        _i: number,
        _r: number,
        permissions: Record<string, string>,
      ) => {
        if (world.refuseMint?.(permissions))
          throw new GitHubError(422, "not granted");
        minted.push(JSON.stringify(permissions));
        return { token: `ghs_${minted.length}`, expires_at: "" };
      },
      revoke: (token: string) => void revoked.push(token),
      collaboratorPermission: () => world.permission ?? "write",
      fileContents: (_r: string, path: string) =>
        path === "soothfast.toml"
          ? (world.toml ?? "[bot]\naccept = true\n")
          : (world.lock ?? '{"version": 3}'),
      pullRequest: () =>
        reads++ > 0 && world.movedTo
          ? { ...pr, head: { ...pr.head, sha: world.movedTo } }
          : pr,
      artifacts: (_r: string, name: string) =>
        world.artifacts ?? [
          {
            id: 5,
            name,
            size_in_bytes: bytes.length,
            expired: false,
            created_at: "2026-01-01T00:00:00Z",
            workflow_run: { id: 9, head_sha: HEAD },
            ...world.artifact,
          },
        ],
      workflowRun: () => ({
        event: "pull_request",
        head_sha: HEAD,
        head_branch: pr.head.ref,
        head_repository: { id: pr.head.repo?.id },
        repository: { id: 42 },
        ...world.run,
      }),
      artifactZip: (_r: string, _id: number, max: number) =>
        bytes.length > max ? undefined : bytes,
      createCommit: (commit: Commit, token: string) => {
        commits.push({ ...commit, token });
        return { oid: "c".repeat(40), url: "https://github.com/c" };
      },
      listComments: () => world.comments ?? [offer(checksum(content))],
      createComment: (_r: string, _n: number, body: string) => {
        replies.push(body);
      },
    };
  const github = new Proxy({} as GitHubApi, {
    get: (_t, name: keyof GitHubApi) => {
      return async (...args: never[]) => {
        calls.push(name);
        const failure = world.fail?.[name];
        if (failure) throw failure;
        assert.ok(fake[name], `unexpected ${name}`);
        return fake[name](...args);
      };
    },
  });
  const work = {
    kind: "accept" as const,
    target: {
      installation: 7,
      repositoryId: 42,
      repository: "acme/widgets",
      defaultBranch: "main",
    },
    number: 12,
    login: "alice",
    body: world.body ?? command(content),
  };
  const app = { github, jwt: "jwt", botLogin: BOT, now: 1_800_000_000 };
  const error = await accept(work, app).then(
    () => undefined,
    (e: unknown) => e,
  );
  assert.deepEqual(
    [...revoked].sort(),
    minted.map((_, i) => `ghs_${i + 1}`).sort(),
    "every minted token is revoked",
  );
  return { calls, replies, commits, minted, error };
}
