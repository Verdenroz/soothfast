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
      return pr;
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

test("a writer's merge label queues a fork's pull request at its labelled head", async () => {
  const pr = forked(MERGE, { maintainer_can_modify: false });
  const { run, calls, comments } = fakeRun(pr);
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.deepEqual(calls, ["enable @abc123"]);
  assert.equal(comments.length, 0);
});

test("a green fork is merged at its labelled head", async () => {
  const pr = forked(MERGE);
  const { run, calls, comments } = fakeRun(pr, {
    enableError: new GitHubError(200, "Pull request is in clean status"),
  });
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.deepEqual(calls, ["enable @abc123", "merge 7@abc123"]);
  assert.equal(comments.length, 0);
});

test("a fork refused for another reason gets a comment and no merge", async () => {
  const pr = forked(MERGE);
  const { run, calls, comments } = fakeRun(pr, {
    enableError: new GitHubError(200, "Auto merge is not allowed"),
  });
  await evaluatePullRequest(run, pr, alice(MERGE));
  assert.deepEqual(calls, ["enable @abc123"]);
  assert.ok(comments[0].body.startsWith(MERGE_REFUSED));
  assert.match(comments[0].body, /`Auto merge is not allowed`/);
});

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

test("a fork update refused over workflow files names the permission", async () => {
  const wordings = [
    "Resource not accessible by integration",
    "refusing to allow a GitHub App to create or update workflow `.github/workflows/ci.yml` without `workflows` permission",
  ];
  for (const wording of wordings) {
    const pr = forked(UPDATE);
    const { run, comments } = fakeRun(pr, {
      updateError: new GitHubError(403, wording),
    });
    await evaluatePullRequest(run, pr, alice(UPDATE));
    assert.match(comments[0].body, /only with the Workflows permission/);
    assert.match(comments[0].body, /Approve that permission/);
  }
});

test("an update that lost a race to another push is only logged", async () => {
  const pr = forked(UPDATE);
  const { run, logs, comments } = fakeRun(pr, {
    updateError: new GitHubError(
      422,
      "expected head sha didn't match current head ref.",
    ),
  });
  await evaluatePullRequest(run, pr, alice(UPDATE));
  assert.match(logs[0], /could not update/);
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
    { defaultBranch: "main" },
    forked(MERGE),
    MERGE,
    new GitHubError(405, "branch `x` @team\n# heading"),
  );
  assert.ok(text.includes("`branch x @team # heading`"));
  assert.ok(!text.includes("\n"));
});
