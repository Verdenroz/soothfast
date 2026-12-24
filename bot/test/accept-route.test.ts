import assert from "node:assert/strict";
import test from "node:test";
import type { GitHubApi } from "../src/github.ts";
import { handle } from "../src/index.ts";
import { route } from "../src/webhook.ts";
import { generateKeys, signWebhook, toPem } from "./keys.ts";

const user = { login: "alice", type: "User" };
const comment = {
  body: "/soothfast accept\nmore",
  user,
  performed_via_github_app: null,
};
const delivery = (patch: Record<string, unknown> = {}) => ({
  action: "created",
  sender: user,
  installation: { id: 7 },
  repository: { id: 42, full_name: "acme/widgets", default_branch: "main" },
  issue: { number: 12, state: "open", pull_request: {} },
  comment,
  ...patch,
});
const routed = (patch?: Record<string, unknown>) =>
  route("issue_comment", delivery(patch) as never);

test("a person's new accept comment on an open pull request is work", () => {
  assert.deepEqual(routed(), {
    kind: "accept",
    target: {
      installation: 7,
      repositoryId: 42,
      repository: "acme/widgets",
      defaultBranch: "main",
    },
    number: 12,
    login: "alice",
    body: comment.body,
  });
});

const bot = { login: "ci[bot]", type: "Bot" };
const ignored: [string, Record<string, unknown>][] = [
  ["an edited comment", { action: "edited" }],
  ["a deleted comment", { action: "deleted" }],
  ["an issue", { issue: { number: 12, state: "open" } }],
  [
    "a closed pull request",
    { issue: { number: 12, state: "closed", pull_request: {} } },
  ],
  ["a bot's comment", { comment: { ...comment, user: bot } }],
  ["a bot sender", { sender: bot }],
  [
    "an app-posted comment",
    { comment: { ...comment, performed_via_github_app: { id: 1 } } },
  ],
  ["any other comment", { comment: { ...comment, body: "lgtm" } }],
  [
    "a quoted command",
    { comment: { ...comment, body: "> /soothfast accept" } },
  ],
];

for (const [name, patch] of ignored) {
  test(`${name} is no work`, () => assert.equal(routed(patch), undefined));
}

test("the body is capped just past the longest command", () => {
  const body = `/soothfast accept ${"a".repeat(100_000)}`;
  const work = routed({ comment: { ...comment, body } });
  assert.equal(work?.kind === "accept" && work.body.length, 65537);
});

test("a delivery reaches the flow with labels off", async () => {
  const keys = await generateKeys();
  const pkcs8 = await crypto.subtle.exportKey("pkcs8", keys.privateKey);
  const env = {
    GITHUB_APP_CLIENT_ID: "Iv1.abc",
    GITHUB_APP_PRIVATE_KEY: toPem("PRIVATE KEY", new Uint8Array(pkcs8)),
    GITHUB_WEBHOOK_SECRET: "hunter2",
  };
  const replies: string[] = [];
  const github = {
    appSlug: async () => "soothfast-bot",
    mintToken: async () => ({ token: "ghs_x", expires_at: "" }),
    revoke: async () => {},
    collaboratorPermission: async () => "admin",
    fileContents: async () => "[bot]\nlabels = false\n",
    createComment: async (_r: string, _n: number, body: string) => {
      replies.push(body);
    },
  } as unknown as GitHubApi;
  const body = JSON.stringify(delivery());
  const request = new Request("https://broker.test/webhook", {
    method: "POST",
    headers: {
      "x-github-event": "issue_comment",
      "x-hub-signature-256": await signWebhook(body, "hunter2"),
    },
    body,
  });
  const waited: Promise<unknown>[] = [];
  const response = await handle(
    request,
    env,
    { github, jwks: async () => [] as never },
    { waitUntil: (p) => void waited.push(p) },
  );
  await Promise.all(waited);
  assert.equal(response.status, 202);
  assert.match(replies[0], /is off here/);
});
