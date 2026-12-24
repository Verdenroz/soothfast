import assert from "node:assert/strict";
import test from "node:test";
import { GitHubError, type GitHubApi } from "../src/github.ts";
import { handle, type Env } from "../src/index.ts";
import { generateKeys, signWebhook, toPem } from "./keys.ts";

const SECRET = "hunter2";
let env: Env;

test.before(async () => {
  const keys = await generateKeys();
  const pkcs8 = new Uint8Array(
    await crypto.subtle.exportKey("pkcs8", keys.privateKey),
  );
  env = {
    GITHUB_APP_CLIENT_ID: "Iv1.abc",
    GITHUB_APP_PRIVATE_KEY: toPem("PRIVATE KEY", pkcs8),
    GITHUB_WEBHOOK_SECRET: SECRET,
  };
});

const pullRequest = {
  number: 5,
  node_id: "PR_node5",
  draft: false,
  labels: [{ name: "soothfast:merge" }],
  auto_merge: null,
  user: { login: "alice" },
  head: {
    sha: "abc123",
    ref: "feature",
    repo: { id: 42, full_name: "acme/widgets" },
  },
  updated_at: "2026-01-01T00:00:00Z",
  state: "open",
  base: { ref: "main", repo: { id: 42, full_name: "acme/widgets" } },
};

function fakeGitHub(
  opts: {
    protection?: Error;
    open?: object[];
    live?: object;
    toml?: string;
    refuseWorkflows?: Error;
    mergeError?: Error;
    held?: string;
  } = {},
) {
  const calls: string[] = [];
  const comments: string[] = [];
  const used: string[] = [];
  const minted: { installation: number; repository: number; perms: object }[] =
    [];
  const revoked: string[] = [];
  const reads: number[] = [];
  const github = {
    async appSlug() {
      return "soothfast-bot";
    },
    async mintToken(installation: number, repository: number, perms: object) {
      minted.push({ installation, repository, perms });
      if ("workflows" in perms && opts.refuseWorkflows)
        throw opts.refuseWorkflows;
      const token = "workflows" in perms ? "ghs_workflows" : "ghs_minted";
      return { token, expires_at: "2026-01-01T01:00:00Z" };
    },
    async fileContents() {
      reads.push(1);
      return opts.toml ?? "[bot]\nlabels = true\n";
    },
    async openPullRequests(_r: string, base: string) {
      calls.push(`list ${base}`);
      return opts.open ?? [];
    },
    async disableAutoMerge(id: string) {
      calls.push(`disable ${id}`);
    },
    async collaboratorPermission(_r: string, login: string) {
      return login === "alice" ? "write" : "read";
    },
    async branchRules() {
      return [{ type: "required_status_checks" }];
    },
    async branchProtection() {
      if (opts.protection) throw opts.protection;
      return {};
    },
    async pullRequest() {
      return { ...pullRequest, ...opts.live };
    },
    async enableAutoMerge(
      id: string,
      method: string,
      oid: string,
      token: string,
    ) {
      used.push(token);
      calls.push(`enable ${id} ${method} ${oid}`);
      if (opts.mergeError) throw new GitHubError(200, "is in clean status");
    },
    async mergePullRequest(_r: string, number: number, sha: string) {
      calls.push(`merge ${number}@${sha}`);
      if (opts.mergeError) throw opts.mergeError;
    },
    async listComments() {
      const user = { login: "soothfast-bot[bot]" };
      return opts.held ? [{ id: 1, body: opts.held, user }] : [];
    },
    async lastLabeler() {
      return "alice";
    },
    async createComment(_r: string, _n: number, body: string) {
      comments.push(body);
    },
    async revoke(token: string) {
      revoked.push(token);
    },
  } as unknown as GitHubApi;
  return { github, calls, comments, used, minted, revoked, reads };
}

const repository = {
  id: 42,
  full_name: "acme/widgets",
  default_branch: "main",
};

const labeled = (login = "alice") => ({
  action: "labeled",
  label: { name: "soothfast:merge" },
  sender: { login },
  installation: { id: 7 },
  repository,
  pull_request: pullRequest,
});

async function deliver(
  fake: ReturnType<typeof fakeGitHub>,
  payload: object,
  opts: { event?: string; secret?: string; env?: Partial<Env> } = {},
) {
  const body = JSON.stringify(payload);
  const request = new Request("https://bot.example/webhook", {
    method: "POST",
    headers: {
      "x-github-event": opts.event ?? "pull_request",
      "x-hub-signature-256": await signWebhook(body, opts.secret ?? SECRET),
    },
    body,
  });
  const pending: Promise<unknown>[] = [];
  const deps = { jwks: async () => undefined, github: fake.github };
  const response = await handle(request, { ...env, ...opts.env }, deps, {
    waitUntil: (p) => void pending.push(p),
  });
  await Promise.all(pending);
  return { status: response.status, pending: pending.length };
}

test("a labeled event by a writer is acknowledged and acted on", async () => {
  const fake = fakeGitHub();
  const result = await deliver(fake, labeled());
  assert.deepEqual(result, { status: 202, pending: 1 });
  assert.deepEqual(fake.calls, ["enable PR_node5 squash abc123"]);
});

test("the token is scoped to the payload's installation and repository", async () => {
  const fake = fakeGitHub();
  await deliver(fake, labeled());
  assert.deepEqual(fake.minted, [
    {
      installation: 7,
      repository: 42,
      perms: { contents: "write", pull_requests: "write" },
    },
  ]);
});

const LAND = { contents: "write", pull_requests: "write" };
const WITH_WORKFLOWS = { ...LAND, workflows: "write" };
const NOT_GRANTED = new GitHubError(422, "permissions not granted");
const FORBIDDEN = new GitHubError(
  403,
  "Resource not accessible by integration",
);
const forkPull = {
  ...pullRequest,
  head: {
    sha: "abc123",
    ref: "feature",
    repo: { id: 9, full_name: "mallory/widgets" },
  },
};
const forkLabeled = () => ({ ...labeled(), pull_request: forkPull });
const perms = (fake: ReturnType<typeof fakeGitHub>) =>
  fake.minted.map((m) => m.perms);

test("a label on a fork's pull request asks for workflows", async () => {
  const fake = fakeGitHub({ live: forkPull });
  await deliver(fake, forkLabeled());
  assert.deepEqual(perms(fake), [LAND, WITH_WORKFLOWS]);
  assert.deepEqual(fake.calls, ["enable PR_node5 squash abc123"]);
  assert.deepEqual(fake.used, ["ghs_workflows"]);
  assert.deepEqual(fake.revoked, ["ghs_minted", "ghs_workflows"]);
});

test("an installation without workflows still acts on the fork's label", async () => {
  const fake = fakeGitHub({ live: forkPull, refuseWorkflows: NOT_GRANTED });
  await deliver(fake, forkLabeled());
  assert.deepEqual(perms(fake), [LAND, WITH_WORKFLOWS]);
  assert.deepEqual(fake.calls, ["enable PR_node5 squash abc123"]);
  assert.deepEqual(fake.used, ["ghs_minted"]);
  assert.deepEqual(fake.revoked, ["ghs_minted"]);
  assert.deepEqual(fake.comments, []);
});

test("a fork refused without workflows is told which permission is missing", async () => {
  const fake = fakeGitHub({
    live: forkPull,
    refuseWorkflows: NOT_GRANTED,
    mergeError: FORBIDDEN,
  });
  await deliver(fake, forkLabeled());
  assert.match(fake.comments[0], /Approve that permission/);
  assert.match(fake.comments[0], /bring the branch up to date with `main`/);
});

test("a fork refused with workflows is not told to approve it", async () => {
  const fake = fakeGitHub({ live: forkPull, mergeError: FORBIDDEN });
  await deliver(fake, forkLabeled());
  assert.match(fake.comments[0], /The App holds it here/);
  assert.doesNotMatch(fake.comments[0], /Approve that permission/);
});

test("a workflows mint that fails otherwise is not retried", async () => {
  const fake = fakeGitHub({ refuseWorkflows: new GitHubError(500, "boom") });
  await deliver(fake, forkLabeled());
  assert.deepEqual(perms(fake), [LAND, WITH_WORKFLOWS]);
  assert.deepEqual(fake.calls, []);
  assert.deepEqual(fake.revoked, ["ghs_minted"]);
});

test("a label that does not act never asks for workflows", async () => {
  const cases = [
    { ...forkLabeled(), sender: { login: "mallory" } },
    { ...forkLabeled(), label: { name: "bug" } },
    { ...labeled() },
  ];
  for (const payload of cases) {
    const fake = fakeGitHub({ live: forkPull });
    await deliver(fake, payload);
    assert.deepEqual(perms(fake), [LAND]);
  }
});

test("a fork retargeted onto the default branch never asks for workflows", async () => {
  const fake = fakeGitHub({
    live: forkPull,
    held: `<!-- soothfast-stack-merge -->\n<!-- held soothfast:merge at abc123 -->`,
  });
  const retargeted = {
    ...forkLabeled(),
    action: "edited",
    label: undefined,
    changes: { base: {} },
  };
  await deliver(fake, retargeted);
  assert.deepEqual(perms(fake), [LAND]);
  assert.deepEqual(fake.used, ["ghs_minted"]);
});

test("a fork's own push and a default-branch push never ask for workflows", async () => {
  const pushed = {
    ...forkLabeled(),
    action: "synchronize",
    label: undefined,
  };
  const fake = fakeGitHub({ open: [forkPull] });
  await deliver(fake, pushed);
  const push = {
    ref: "refs/heads/main",
    sender: { login: "alice" },
    installation: { id: 7 },
    repository,
  };
  await deliver(fake, push, { event: "push" });
  assert.deepEqual(perms(fake), [LAND, LAND]);
});

test("the token is revoked after the work", async () => {
  const fake = fakeGitHub();
  await deliver(fake, labeled());
  assert.deepEqual(fake.revoked, ["ghs_minted"]);
});

test("the token is revoked when the work fails", async () => {
  const fake = fakeGitHub({ protection: new GitHubError(500, "boom") });
  const result = await deliver(fake, labeled());
  assert.equal(result.status, 202);
  assert.deepEqual(fake.revoked, ["ghs_minted"]);
  assert.deepEqual(fake.calls, []);
});

test("a labeler without write access is not acted on", async () => {
  const fake = fakeGitHub();
  await deliver(fake, labeled("mallory"));
  assert.deepEqual(fake.calls, []);
});

test("a redelivered labeled event does not queue a head that moved", async () => {
  const fake = fakeGitHub({ live: { head: { sha: "def456" } } });
  await deliver(fake, labeled());
  assert.deepEqual(fake.calls, []);
});

test("a synchronize does not re-enable a merge a writer labelled earlier", async () => {
  const fake = fakeGitHub();
  const pushed = { ...labeled(), action: "synchronize", label: undefined };
  const result = await deliver(fake, pushed);
  assert.equal(result.status, 202);
  assert.deepEqual(fake.calls, []);
});

test("a pull request with no labels costs no token", async () => {
  const fake = fakeGitHub();
  const bare = {
    ...labeled(),
    action: "synchronize",
    pull_request: { ...pullRequest, labels: [] },
  };
  const result = await deliver(fake, bare);
  assert.deepEqual(result, { status: 200, pending: 0 });
  assert.deepEqual(fake.minted, []);
});

test("a push to the default branch evaluates open pull requests", async () => {
  const fake = fakeGitHub();
  const push = {
    ref: "refs/heads/main",
    sender: { login: "alice" },
    installation: { id: 7 },
    repository,
  };
  const result = await deliver(fake, push, { event: "push" });
  assert.equal(result.status, 202);
  assert.deepEqual(fake.calls, ["list main"]);
});

test("a push that changes soothfast.toml drops the cached config", async () => {
  const fake = fakeGitHub();
  const base = {
    ref: "refs/heads/main",
    sender: { login: "alice" },
    installation: { id: 7 },
    repository: { ...repository, id: 4242 },
  };
  const quiet = {
    ...base,
    commits: [{ added: [], modified: ["a"], removed: [] }],
  };
  const edit = {
    ...base,
    commits: [{ added: [], modified: ["soothfast.toml"], removed: [] }],
  };
  await deliver(fake, quiet, { event: "push" });
  await deliver(fake, quiet, { event: "push" });
  assert.equal(fake.reads.length, 1);
  await deliver(fake, edit, { event: "push" });
  assert.equal(fake.reads.length, 2);
});

test("an opted-out repository is not minted for again within the ttl", async () => {
  const fake = fakeGitHub({ toml: "[bot]\nlabels = false\n" });
  const off = { ...labeled(), repository: { ...repository, id: 7777 } };
  await deliver(fake, off);
  await deliver(fake, off);
  assert.equal(fake.minted.length, 1);
  assert.equal(fake.reads.length, 1);
});

test("a push cancels a queued merge on a do-not-merge pull request", async () => {
  const held = {
    ...pullRequest,
    node_id: "PR_held",
    labels: [{ name: "do-not-merge" }],
    auto_merge: {},
  };
  const fake = fakeGitHub({ open: [held] });
  const push = {
    ref: "refs/heads/main",
    sender: { login: "alice" },
    installation: { id: 7 },
    repository,
  };
  await deliver(fake, push, { event: "push" });
  assert.deepEqual(fake.calls, ["list main", "disable PR_held"]);
});

test("a signed ping is acknowledged with no token minted", async () => {
  const fake = fakeGitHub();
  const result = await deliver(fake, { zen: "hi" }, { event: "ping" });
  assert.deepEqual(result, { status: 200, pending: 0 });
  assert.deepEqual(fake.minted, []);
});

test("an event we do not handle is acknowledged without work", async () => {
  const fake = fakeGitHub();
  const closed = { ...labeled(), action: "closed" };
  assert.equal((await deliver(fake, closed)).status, 200);
  assert.deepEqual(fake.minted, []);
});

test("a bad signature is refused with no token minted", async () => {
  const fake = fakeGitHub();
  const result = await deliver(fake, labeled(), { secret: "other" });
  assert.deepEqual(result, { status: 401, pending: 0 });
  assert.deepEqual(fake.minted, []);
});

test("an empty webhook secret is a 500 before any signature work", async () => {
  const fake = fakeGitHub();
  const result = await deliver(fake, labeled(), {
    env: { GITHUB_WEBHOOK_SECRET: "" },
  });
  assert.deepEqual(result, { status: 500, pending: 0 });
});

test("missing App credentials are a 500", async () => {
  const fake = fakeGitHub();
  const result = await deliver(fake, labeled(), {
    env: { GITHUB_APP_PRIVATE_KEY: "" },
  });
  assert.equal(result.status, 500);
});
