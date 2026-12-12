import assert from "node:assert/strict";
import test from "node:test";
import {
  GitHubError,
  type GitHubApi,
  type IssueComment,
  type PullRequest,
} from "../src/github.ts";
import { evaluatePullRequest } from "../src/labels.ts";
import { HELD_MERGE, HELD_UPDATE, UPDATE_CONFLICT } from "../src/stack.ts";

const MERGE = "soothfast:merge";
const UPDATE = "soothfast:update";
const HOLD = "do-not-merge";
const BOT = "soothfast-bot[bot]";
const HEAD = "abc123";

function pull(overrides: Partial<PullRequest> & { names?: string[] } = {}) {
  const { names = [MERGE], ...rest } = overrides;
  return {
    number: 7,
    node_id: "PR_node7",
    draft: false,
    labels: names.map((name) => ({ name })),
    auto_merge: null,
    user: { login: "alice" },
    head: {
      sha: HEAD,
      ref: "feature-b",
      repo: { id: 1, full_name: "acme/widgets" },
    },
    base: { ref: "feature-a", repo: { id: 1, full_name: "acme/widgets" } },
    updated_at: "2026-01-01T00:00:00Z",
    ...rest,
  } satisfies PullRequest;
}

interface World {
  parents?: string[];
  comments?: IssueComment[];
  live?: Partial<PullRequest>;
  labelers?: Record<string, string>;
  permissions?: Record<string, string>;
  compareStatus?: string;
  updateError?: Error;
}

let nextRepositoryId = 1000;

function fakeRun(world: World = {}) {
  const calls: string[] = [];
  const logs: string[] = [];
  const comments = [...(world.comments ?? [])];
  let nextComment = 100;
  const github = {
    async fileContents() {
      return '[bot]\nlabels = true\nupdate = "always"\n';
    },
    async openPullRequestsFrom(_r: string, head: string) {
      calls.push(`from ${head}`);
      return (world.parents ?? []).includes(head) ? [pull()] : [];
    },
    async lastLabeler(_r: string, _issue: number, label: string) {
      calls.push(`labeler ${label}`);
      return world.labelers?.[label];
    },
    async collaboratorPermission(_r: string, login: string) {
      return world.permissions?.[login] ?? "write";
    },
    async branchRules() {
      return [{ type: "required_status_checks" }];
    },
    async branchProtection() {
      return {};
    },
    async compare() {
      return { status: world.compareStatus ?? "identical", files: [] };
    },
    async updateBranch(_r: string, number: number, sha: string) {
      calls.push(`update ${number}@${sha}`);
      if (world.updateError) throw world.updateError;
    },
    async pullRequest(_r: string, number: number) {
      calls.push(`pull ${number}`);
      return {
        ...pull(),
        base: { ...pull().base, ref: "main" },
        ...world.live,
      };
    },
    async enableAutoMerge(id: string, method: string, oid: string) {
      calls.push(`enable ${id} ${method} ${oid}`);
    },
    async listComments() {
      calls.push("comments");
      return comments;
    },
    async createComment(_r: string, _issue: number, body: string) {
      calls.push("comment");
      const posted = {
        id: nextComment++,
        body,
        html_url: "",
        user: { login: BOT },
      };
      comments.push(posted);
      return posted;
    },
    async updateComment(_r: string, id: number, body: string) {
      calls.push(`edit ${id}`);
      const found = comments.find((c) => c.id === id)!;
      found.body = body;
      return found;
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

const by = (login: string, label = MERGE) => ({ label, login });
const acting = (calls: string[]) =>
  calls.filter((c) => /^(enable|merge|update)/.test(c));

test("a writer's merge label on an upper layer is held with one comment", async () => {
  const { run, calls, logs, comments } = fakeRun({ parents: ["feature-a"] });
  await evaluatePullRequest(run, pull(), by("alice"));
  assert.deepEqual(acting(calls), []);
  assert.deepEqual(logs, [
    "#7: not merging yet, it targets feature-a, not main",
  ]);
  assert.equal(comments.length, 1);
  assert.ok(comments[0].body.startsWith(HELD_MERGE));
  assert.match(comments[0].body, /<!-- held soothfast:merge at abc123 -->/);
});

test("labelling the same head again leaves the held comment as it is", async () => {
  const { run, calls, comments } = fakeRun({ parents: ["feature-a"] });
  await evaluatePullRequest(run, pull(), by("alice"));
  await evaluatePullRequest(run, pull(), by("alice"));
  assert.equal(comments.length, 1);
  assert.deepEqual(
    calls.filter((c) => c === "comment" || c.startsWith("edit")),
    ["comment"],
  );
});

test("labelling a new head edits the held comment", async () => {
  const { run, calls, comments } = fakeRun({ parents: ["feature-a"] });
  await evaluatePullRequest(run, pull(), by("alice"));
  const moved = pull({ head: { ...pull().head, sha: "def456" } });
  await evaluatePullRequest(run, moved, by("alice"));
  assert.equal(comments.length, 1);
  assert.equal(calls.at(-1), "edit 100");
  assert.match(comments[0].body, /at def456 -->/);
});

test("someone else's comment with the marker is not edited", async () => {
  const forged = {
    id: 1,
    body: `${HELD_MERGE}\n<!-- held soothfast:merge at abc123 -->`,
    html_url: "",
    user: { login: "mallory" },
  };
  const { run, comments } = fakeRun({
    parents: ["feature-a"],
    comments: [forged],
  });
  await evaluatePullRequest(run, pull(), by("alice"));
  assert.equal(comments.length, 2);
  assert.equal(comments[0].body, forged.body);
});

test("an ignore label on a layer holds nothing and comments nothing", async () => {
  const { run, calls, logs } = fakeRun({ parents: ["feature-a"] });
  await evaluatePullRequest(run, pull({ names: [MERGE, HOLD] }), by("alice"));
  assert.deepEqual(calls, ["from feature-a"]);
  assert.deepEqual(logs, []);
});

test("a merge label from someone who cannot write is not held", async () => {
  const { run, comments, logs } = fakeRun({
    parents: ["feature-a"],
    permissions: { bob: "triage" },
  });
  await evaluatePullRequest(run, pull(), by("bob"));
  assert.equal(comments.length, 0);
  assert.match(logs[0], /ignoring soothfast:merge, applied by bob \(triage\)/);
});

test("an update label on an upper layer is skipped with one comment", async () => {
  const { run, calls, logs, comments } = fakeRun({
    parents: ["feature-a"],
    compareStatus: "behind",
  });
  const pr = pull({ names: [UPDATE] });
  await evaluatePullRequest(run, pr, by("alice", UPDATE));
  await evaluatePullRequest(run, pr, by("alice", UPDATE));
  assert.deepEqual(acting(calls), []);
  assert.equal(logs[0], "#7: not updating, it targets feature-a, not main");
  assert.equal(comments.length, 1);
  assert.ok(comments[0].body.startsWith(HELD_UPDATE));
});

test("a later event on a labelled upper layer only logs", async () => {
  const { run, calls, logs } = fakeRun({ parents: ["feature-a"] });
  await evaluatePullRequest(run, pull({ names: [MERGE, UPDATE] }));
  assert.deepEqual(calls, ["from feature-a"]);
  assert.deepEqual(logs, ["#7: not updating, it targets feature-a, not main"]);
});

test("a pull request into a branch no open pull request comes from is left alone", async () => {
  const { run, calls, logs } = fakeRun();
  await evaluatePullRequest(run, pull(), by("alice"));
  assert.deepEqual(calls, ["from feature-a"]);
  assert.deepEqual(logs, []);
});

test("a GitHub stack layer is recognised without looking up its parent", async () => {
  const { run, calls, comments } = fakeRun();
  const layer = pull({ stack: { base: { ref: "main" } } });
  await evaluatePullRequest(run, layer, by("alice"));
  assert.ok(!calls.some((c) => c.startsWith("from")));
  assert.equal(comments.length, 1);
});

test("a GitHub stack bound for another branch is left alone", async () => {
  const { run, calls } = fakeRun();
  const layer = pull({ stack: { base: { ref: "release/1.x" } } });
  await evaluatePullRequest(run, layer, by("alice"));
  assert.deepEqual(calls, []);
});

const retargeted = (
  overrides: Partial<PullRequest> & { names?: string[] } = {},
) => pull({ base: { ...pull().base, ref: "main" }, ...overrides });

async function heldThenRetargeted(world: World, after = retargeted()) {
  const fake = fakeRun({ parents: ["feature-a"], ...world });
  await evaluatePullRequest(fake.run, pull(), by("alice"));
  fake.calls.length = 0;
  fake.logs.length = 0;
  await evaluatePullRequest(fake.run, after, undefined, true);
  return fake;
}

test("a held layer is queued at its labelled head once it targets the default branch", async () => {
  const { calls } = await heldThenRetargeted({
    labelers: { [MERGE]: "alice" },
  });
  assert.deepEqual(acting(calls), ["enable PR_node7 squash abc123"]);
});

test("a held layer whose head moved is not queued and says so once", async () => {
  const moved = retargeted({ head: { ...pull().head, sha: "def456" } });
  const { run, calls, logs, comments } = await heldThenRetargeted(
    { labelers: { [MERGE]: "alice" } },
    moved,
  );
  assert.deepEqual(acting(calls), []);
  assert.deepEqual(logs, [
    "#7: not merging, the head moved since soothfast:merge",
  ]);
  assert.equal(comments.length, 1);
  assert.match(comments[0].body, /now at def456/);
  await evaluatePullRequest(run, moved, undefined, true);
  assert.equal(comments.length, 1);
  assert.deepEqual(acting(calls), []);
});

test("a held layer whose head moves before the live read is not queued", async () => {
  const { calls, logs } = await heldThenRetargeted({
    labelers: { [MERGE]: "alice" },
    live: { head: { ...pull().head, sha: "def456" } },
  });
  assert.deepEqual(acting(calls), []);
  assert.match(logs.at(-1)!, /changed since soothfast:merge was applied/);
});

test("an ignore label added to a held layer keeps it from being queued", async () => {
  const { calls } = await heldThenRetargeted(
    { labelers: { [MERGE]: "alice" } },
    retargeted({ names: [MERGE, HOLD] }),
  );
  assert.deepEqual(acting(calls), []);
  assert.ok(!calls.includes("comments"));
});

test("a held layer whose label came off is not queued", async () => {
  const { calls } = await heldThenRetargeted(
    { labelers: { [MERGE]: "alice" } },
    retargeted({ names: [] }),
  );
  assert.deepEqual(acting(calls), []);
});

test("a held layer relabelled by someone who cannot write is not queued", async () => {
  const { calls, logs } = await heldThenRetargeted({
    labelers: { [MERGE]: "bob" },
    permissions: { bob: "triage" },
  });
  assert.deepEqual(acting(calls), []);
  assert.match(logs[0], /ignoring soothfast:merge, applied by bob/);
});

test("a retarget with no held label queues nothing", async () => {
  const { run, calls } = fakeRun({ labelers: { [MERGE]: "alice" } });
  await evaluatePullRequest(run, retargeted(), undefined, true);
  assert.deepEqual(acting(calls), []);
});

test("a retargeted layer that conflicts on update gets one comment", async () => {
  const { run, calls, comments } = fakeRun({
    labelers: { [UPDATE]: "alice" },
    compareStatus: "diverged",
    updateError: new GitHubError(422, "merge conflict between base and head"),
  });
  const pr = retargeted({ names: [UPDATE] });
  await evaluatePullRequest(run, pr, undefined, true);
  await evaluatePullRequest(run, pr, undefined, true);
  assert.deepEqual(acting(calls), ["update 7@abc123", "update 7@abc123"]);
  assert.equal(comments.length, 1);
  assert.ok(comments[0].body.startsWith(UPDATE_CONFLICT));
});

test("an update conflict outside a retarget is only logged", async () => {
  const { run, comments, logs } = fakeRun({
    labelers: { [UPDATE]: "alice" },
    compareStatus: "diverged",
    updateError: new GitHubError(422, "merge conflict between base and head"),
  });
  await evaluatePullRequest(run, retargeted({ names: [UPDATE] }));
  assert.equal(comments.length, 0);
  assert.match(logs[0], /could not update \(422: merge conflict/);
});
