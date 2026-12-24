import assert from "node:assert/strict";
import test from "node:test";
import {
  GitHubError,
  type GitHubApi,
  type PullRequest,
} from "../src/github.ts";
import { evaluateOpen, evaluatePullRequest } from "../src/labels.ts";
import {
  MERGE_REFUSED,
  UPDATE_REFUSED,
  closedToEdits,
  mergeRefusedText,
} from "../src/refusal.ts";

const MERGE = "soothfast:merge";
const UPDATE = "soothfast:update";
const BOT = "soothfast-bot[bot]";

function forked(label: string, overrides: Partial<PullRequest> = {}) {
  return {
    number: 7,
    node_id: "PR_node7",
    draft: false,
    labels: [{ name: label }],
    auto_merge: null,
    user: { login: "mallory" },
    head: {
      sha: "abc123",
      ref: "feature",
      repo: { id: 2, full_name: "mallory/widgets" },
    },
    base: { ref: "main", repo: { id: 1, full_name: "acme/widgets" } },
    maintainer_can_modify: true,
    updated_at: "2026-01-01T00:00:00Z",
    ...overrides,
  } satisfies PullRequest;
}

interface World {
  enableError?: Error;
  mergeError?: Error;
  updateError?: Error;
  live?: Partial<PullRequest>;
  afterRefusal?: Partial<PullRequest>;
  permission?: string;
  open?: PullRequest[];
}

let nextRepositoryId = 9000;

function fakeRun(pr: PullRequest, world: World = {}) {
  const calls: string[] = [];
  const logs: string[] = [];
  const comments: { id: number; body: string; user: { login: string } }[] = [];
  const github = {
    async fileContents() {
      return '[bot]\nlabels = true\nupdate = "always"\n';
    },
    async openPullRequests() {
      return world.open ?? [];
    },
    async lastLabeler() {
      return "alice";
    },
    async collaboratorPermission() {
      return world.permission ?? "admin";
    },
    async branchRules() {
      return [{ type: "required_status_checks" }];
    },
    async branchProtection() {
      return {};
    },
    async compare() {
      calls.push("compare");
      return { status: "diverged", files: [] };
    },
    async pullRequest() {
      const refused = calls.some((c) => c.startsWith("enable"));
      return { ...pr, ...world.live, ...(refused && world.afterRefusal) };
    },
    async enableAutoMerge(_id: string, _method: string, oid: string) {
      calls.push(`enable @${oid}`);
      if (world.enableError) throw world.enableError;
    },
    async mergePullRequest(_r: string, number: number, sha: string) {
      calls.push(`merge ${number}@${sha}`);
      if (world.mergeError) throw world.mergeError;
    },
    async updateBranch(_r: string, number: number, sha: string) {
      calls.push(`update ${number}@${sha}`);
      if (world.updateError) throw world.updateError;
    },
    async listComments() {
      return comments;
    },
    async createComment(_r: string, _n: number, body: string) {
      comments.push({ id: comments.length, body, user: { login: BOT } });
    },
    async updateComment(_r: string, id: number, body: string) {
      comments[id].body = body;
    },
  } as unknown as GitHubApi;
  const run = {
    github,
    token: "ghs_x",
    repositoryId: ++nextRepositoryId,
    repository: "acme/widgets",
    defaultBranch: "main",
    fresh: false,
    botLogin: BOT,
    log: (message: string) => logs.push(message),
  };
  return { run, calls, logs, comments };
}

const alice = (label: string) => ({ label, login: "alice" });
const REFUSAL = new GitHubError(200, "Resource not accessible by integration");

test("a writer's merge label queues a fork's pull request at its labelled head", async () => {
  const pr = forked(MERGE, { maintainer_can_modify: false });
  const { run, calls, comments } = fakeRun(pr);
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.deepEqual(calls, ["enable @abc123"]);
  assert.equal(comments.length, 0);
});

test("a green fork is merged at its labelled head whatever words refuse auto-merge", async () => {
  for (const mergeable_state of ["clean", "unstable", "has_hooks"]) {
    const pr = forked(MERGE);
    const { run, calls, comments } = fakeRun(pr, {
      enableError: REFUSAL,
      live: { mergeable_state },
    });
    await evaluatePullRequest(run, pr, alice(MERGE));
    assert.deepEqual(calls, ["enable @abc123", "merge 7@abc123"]);
    assert.equal(comments.length, 0);
  }
});

test("a refused fork that is not known to be green gets a comment and no merge", async () => {
  for (const mergeable_state of ["blocked", "behind", "dirty", "unknown"]) {
    const pr = forked(MERGE);
    const { run, calls, comments } = fakeRun(pr, {
      enableError: REFUSAL,
      live: { mergeable_state },
    });
    await evaluatePullRequest(run, pr, alice(MERGE));
    assert.deepEqual(calls, ["enable @abc123"]);
    assert.ok(comments[0].body.startsWith(MERGE_REFUSED));
    assert.match(comments[0].body, /`Resource not accessible by integration`/);
  }
});

for (const [name, change] of [
  ["put on hold", { labels: [{ name: MERGE }, { name: "do-not-merge" }] }],
  ["unlabelled", { labels: [] }],
  ["pushed to", { head: { ...forked(MERGE).head, sha: "def456" } }],
  ["retargeted", { base: { ...forked(MERGE).base, ref: "release" } }],
] as const) {
  test(`a green fork ${name} during the refusal is not merged`, async () => {
    const pr = forked(MERGE);
    const { run, calls } = fakeRun(pr, {
      enableError: REFUSAL,
      live: { mergeable_state: "clean" },
      afterRefusal: change as Partial<PullRequest>,
    });
    await evaluatePullRequest(run, pr, alice(MERGE));
    assert.deepEqual(calls, ["enable @abc123"]);
  });
}

test("a merge refused twice keeps one comment with GitHub's latest reason", async () => {
  const pr = forked(MERGE);
  const world: World = {
    enableError: new GitHubError(200, "Pull request is in clean status"),
    mergeError: new GitHubError(403, "first reason"),
  };
  const { run, comments } = fakeRun(pr, world);
  await evaluatePullRequest(run, pr, alice(MERGE));
  world.mergeError = new GitHubError(405, "second reason");
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.equal(comments.length, 1);
  assert.match(comments[0].body, /`second reason`/);
});

test("the fork author's own merge label does nothing", async () => {
  const pr = forked(MERGE);
  const { run, calls, comments } = fakeRun(pr, { permission: "read" });
  await evaluatePullRequest(run, pr, { label: MERGE, login: "mallory" });
  assert.deepEqual(calls, []);
  assert.equal(comments.length, 0);
});

test("a fork that allows edits is updated at the head it was seen at", async () => {
  const pr = forked(UPDATE);
  const { run, calls, comments } = fakeRun(pr);
  await evaluatePullRequest(run, pr, alice(UPDATE));
  assert.deepEqual(calls, ["compare", "update 7@abc123"]);
  assert.equal(comments.length, 0);
});

test("a fork closed to edits is not updated and the comment says why", async () => {
  const pr = forked(UPDATE, { maintainer_can_modify: false });
  const { run, calls, logs, comments } = fakeRun(pr);
  await evaluatePullRequest(run, pr, alice(UPDATE));
  assert.deepEqual(calls, []);
  assert.deepEqual(logs, ["#7: not updating, its fork does not allow edits"]);
  assert.ok(comments[0].body.startsWith(UPDATE_REFUSED));
  assert.match(comments[0].body, /Allow edits by maintainers/);
});

test("a fork closed to edits is still merged", async () => {
  const pr = forked(MERGE, {
    labels: [{ name: UPDATE }, { name: MERGE }],
    maintainer_can_modify: false,
  });
  const { run, calls, comments } = fakeRun(pr);
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.deepEqual(calls, ["enable @abc123"]);
  assert.equal(comments.length, 0);
});

test("a sweep logs a refused fork update without commenting", async () => {
  const listed = forked(UPDATE, { maintainer_can_modify: undefined });
  const { run, logs, comments } = fakeRun(listed, {
    open: [listed],
    updateError: new GitHubError(403, "Forbidden"),
  });
  await evaluateOpen(run);
  assert.deepEqual(logs, ["#7: could not update (403: Forbidden)"]);
  assert.equal(comments.length, 0);
});

test("only a fork is closed to edits", () => {
  const same = { id: 1, full_name: "acme/widgets" };
  const head = { sha: "abc123", ref: "feature", repo: same };
  const off = { maintainer_can_modify: false };
  assert.ok(!closedToEdits(forked(UPDATE, { ...off, head })));
  assert.ok(closedToEdits(forked(UPDATE, off)));
  assert.ok(!closedToEdits(forked(UPDATE)));
});

test("GitHub's reason cannot leave its code span", () => {
  const text = mergeRefusedText(
    MERGE,
    "abc123",
    new GitHubError(405, "branch `x` @team\n# heading"),
  );
  assert.ok(text.includes("`branch x @team # heading`"));
  assert.ok(!text.includes("\n"));
});
