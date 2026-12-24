import assert from "node:assert/strict";
import test from "node:test";
import { GitHubError } from "../src/github.ts";
import {
  BOT,
  DOCS,
  GATE,
  HEAD,
  MOVED,
  checksum,
  command,
  offer,
  play,
  proposal,
  type World,
} from "./accept-world.ts";
import { zip } from "./zips.ts";

test.beforeEach((t) => {
  t.mock.method(console, "log", () => {});
  t.mock.method(console, "error", () => {});
});

async function refused(world: World, pattern: RegExp) {
  const result = await play(world);
  assert.equal(result.commits.length, 0);
  assert.equal(result.replies.length, 1);
  assert.match(result.replies[0], pattern);
  assert.match(result.replies[0], /Nothing was changed/);
  assert.ok(!result.minted.includes('{"contents":"write"}'));
  return result;
}

test("a writer's command commits the lock files and reports them", async () => {
  const { commits, replies, minted } = await play();
  assert.deepEqual(minted, [
    '{"contents":"read","pull_requests":"write","actions":"read"}',
    '{"contents":"write"}',
  ]);
  const [commit] = commits;
  assert.equal(commit.token, "ghs_2");
  assert.equal(commit.repository, "acme/widgets");
  assert.equal(commit.branch, "feature");
  assert.equal(commit.expectedHead, HEAD);
  assert.equal(commit.headline, "chore: accept 1 regression and 1 docs bind");
  assert.equal(
    commit.body,
    "- gate pkg::bench\n- docs pkg::item\n\nReason: the new path is right\n\nAccepted by alice.",
  );
  assert.match(commit.files[0].path, /^soothfast\.lock\.d\/gate\/pkg\.bench@/);
  assert.equal(
    JSON.parse(commit.files[0].content).justifications[0].text,
    "the new path is right",
  );
  assert.equal(commit.files[1].content, `2 ${DOCS.fingerprint}\n`);
  assert.match(replies[0], /https:\/\/github\.com\/c/);
  assert.match(replies[0], /instructions: 288000 -> 412345/);
  assert.match(replies[0], /docs\/x\.md:12/);
});

test("plurals follow the counts and absent parts are left out", async () => {
  const content = proposal({
    gate: [GATE, { ...GATE, item: "pkg::other" }],
  });
  const body = command(content, ["gate pkg::bench", "gate pkg::other"]);
  const { commits, replies, calls } = await play({ content, body });
  assert.equal(commits[0].headline, "chore: accept 2 regressions");
  assert.match(replies[0], /gate pkg::other\n  instructions: 288000 -> 412345/);
  assert.equal(calls.filter((c) => c === "fileContents").length, 1);
});

for (const permission of ["none", "read", "triage"]) {
  test(`a ${permission} user gets no reply`, async () => {
    const result = await play({ permission });
    assert.deepEqual(result.replies, []);
    assert.deepEqual(result.calls, [
      "mintToken",
      "collaboratorPermission",
      "revoke",
    ]);
  });
}

test("a stranger learns nothing about a missing grant", async () => {
  const result = await play({
    permission: "read",
    refuseMint: (p) => "actions" in p,
  });
  assert.deepEqual(result.replies, []);
});

test("a missing Actions grant is named", async () => {
  const result = await refused(
    { refuseMint: (p) => "actions" in p },
    /Actions: Read-only/,
  );
  assert.deepEqual(result.minted, ['{"pull_requests":"write"}']);
});

test("accept off says how to turn it on", async () => {
  await refused({ toml: "[bot]\nlabels = true\n" }, /accept = true/);
  await refused({ toml: "[bot]\nacept = true\n" }, /unknown keys/);
});

test("a command without a reason is told so", async () => {
  const body = command().replace(/\nreason:.*/, "");
  await refused({ body }, /no `reason:` line/);
});

test("a moved head is refused", async () => {
  await refused({ head: { sha: MOVED } }, new RegExp(MOVED.slice(0, 12)));
  await refused({ pr: { state: "closed" } }, /not open/);
});

test("only a proposal the bot's verdict offers for the head is taken", async () => {
  const sum = checksum(proposal());
  for (const comments of [
    [],
    [offer("0".repeat(32))],
    [offer(sum, MOVED)],
    [{ ...offer(sum), user: { login: "mallory" } }],
    [{ ...offer(sum), body: `<!-- soothfast-verdict -->\n${command()}` }],
  ]) {
    const { calls } = await refused({ comments }, /does not offer this/);
    assert.ok(!calls.includes("artifacts"));
  }
});

test("an artifact that is not what its checksum says is refused", async () => {
  const sum = "0".repeat(32);
  const body = command().replace(checksum(proposal()), sum);
  await refused({ body, comments: [offer(sum)] }, /have the checksum/);
});

test("an artifact of another head or an expired one is not used", async () => {
  for (const artifact of [
    { workflow_run: { id: 9, head_sha: MOVED } },
    { workflow_run: null },
    { expired: true },
    { name: "soothfast-accept-other" },
  ]) {
    const { calls } = await refused({ artifact }, /No unexpired artifact/);
    assert.ok(!calls.includes("artifactZip"));
  }
});

test("the newest matching artifact is the one read", async () => {
  const at = (created_at: string, size_in_bytes: number) => ({
    id: 5,
    name: `soothfast-accept-${checksum(proposal())}`,
    size_in_bytes,
    expired: false,
    created_at,
    workflow_run: { id: 9, head_sha: HEAD },
  });
  const artifacts = [
    at("2026-01-01T00:00:00Z", 1e9),
    at("2026-01-02T00:00:00Z", 10),
  ];
  assert.equal((await play({ artifacts })).commits.length, 1);
});

test("another pull request's run is refused", async () => {
  for (const run of [
    { head_branch: "elsewhere" },
    { head_repository: { id: 1 } },
    { repository: { id: 1 } },
    { event: "push" },
    { head_sha: MOVED },
  ])
    await refused({ run }, /workflow run/);
  const content = proposal({ pull_request: 13 });
  await refused({ content }, /another pull request/);
  await refused({ content: proposal({ head: MOVED }) }, /another pull request/);
});

test("an artifact that is too big or not as expected is refused", async () => {
  await refused({ artifact: { size_in_bytes: 262145 } }, /too large/);
  await refused({ zip: new Uint8Array(262145) }, /too large/);
  const bomb = " ".repeat(2_000_000);
  await refused(
    { entries: [{ name: "proposal.json", data: bomb, declaredSize: 2 }] },
    /too large/,
  );
  const two = [
    { name: "proposal.json", data: proposal() },
    { name: "x", data: "" },
  ];
  await refused({ entries: two }, /only proposal\.json/);
  await refused(
    { zip: zip([{ name: "../proposal.json", data: proposal() }]) },
    /only proposal\.json/,
  );
});

test("a hostile item name never reaches a path or a mention", async () => {
  const item = "../../x @octocat ```";
  const content = proposal({ gate: [{ ...GATE, item }] });
  await refused({ content }, /schema/);

  const safe = "../../.github/x @octocat";
  const hostile = proposal({ gate: [{ ...GATE, item: safe }] });
  const body = command(hostile, [`gate ${safe}`]);
  const { commits, replies } = await play({ content: hostile, body });
  assert.match(
    commits[0].files[0].path,
    /^soothfast\.lock\.d\/gate\/github\.x\.octocat@[0-9a-f]{16}\.json$/,
  );
  assert.ok(!commits[0].body.includes("@octocat"));
  assert.match(replies[0], /```\n[^]*@octocat[^]*\n```/);
});

test("a fence in proposal text cannot close the reply's fence", async () => {
  const at = ["a\n````\n@octocat\u0007"];
  const content = proposal({ docs: [{ ...DOCS, at }] });
  const { replies } = await play({ content });
  assert.match(replies[0], /`````\n[^]*@octocat\n`````/);
  assert.ok(!replies[0].includes("\u0007"));
});

test("every unknown item is named and nothing is taken", async () => {
  const body = command(proposal(), [
    "gate pkg::bench",
    "gate pkg::nope",
    "docs pkg::bench",
  ]);
  const { replies } = await refused({ body }, /not in the proposal/);
  assert.match(replies[0], /gate pkg::nope\ndocs pkg::bench/);
});

test("docs binds need a migrated lock", async () => {
  for (const lock of ['{"version": 2}', "not json", ""])
    await refused({ lock }, /cargo soothfast docs migrate/);
});

test("the default branch is never committed to", async () => {
  await refused({ head: { ref: "main" } }, /default branch/);
});

const fork = { repo: { id: 77, full_name: "bob/widgets" } };

test("a fork that allows edits gets the commit", async () => {
  const { commits } = await play({
    head: fork,
    pr: { maintainer_can_modify: true },
  });
  assert.equal(commits[0].repository, "bob/widgets");
});

test("walltime from a fork is refused and from the repository is not", async () => {
  const walltime = { walltime_median_ns: 5 };
  const gate = [{ ...GATE, metrics: walltime, reference: walltime }];
  const content = proposal({ gate });
  const { replies } = await refused({ content, head: fork }, /Walltime/);
  assert.match(replies[0], /gate pkg::bench/);
  assert.equal((await play({ content })).commits.length, 1);
});

test("a fork that does not allow edits gets the files", async () => {
  const { commits, replies, minted } = await play({ head: fork });
  assert.equal(commits.length, 0);
  assert.equal(minted.length, 1);
  assert.match(replies[0], /does not allow edits/);
  assert.match(replies[0], /soothfast\.lock\.d\/docs\/pkg\.item@/);
  assert.match(replies[0], new RegExp(`2 ${DOCS.fingerprint}`));
  assert.match(replies[0], /"version": 1/);
});

test("a fork GitHub refuses gets the files and why", async () => {
  const { replies } = await play({
    head: fork,
    pr: { maintainer_can_modify: true },
    fail: { createCommit: new GitHubError(200, "Resource not accessible") },
  });
  assert.match(replies[0], /GitHub refused/);
  assert.match(replies[0], /Resource not accessible/);
  assert.match(replies[0], /soothfast\.lock\.d\/gate\//);
});

test("files that do not fit a comment point at the CLI", async () => {
  const gate = Array.from({ length: 300 }, (_, i) => ({
    ...GATE,
    item: `pkg::bench_${i}`,
  }));
  const content = proposal({ gate });
  const body = command(
    content,
    gate.map((g) => `gate ${g.item}`),
  );
  const { replies } = await play({ content, body, head: fork });
  assert.match(replies[0], /cargo soothfast gate accept/);
  assert.ok(replies[0].length < 65536);
});

test("a commit race reports the new head", async () => {
  const { replies } = await play({
    movedTo: MOVED,
    fail: { createCommit: new GitHubError(200, "Expected branch") },
  });
  assert.match(replies[0], new RegExp(`moved to \`${MOVED.slice(0, 12)}`));
  assert.match(replies[0], /Nothing was changed/);
});

test("a refused commit on an unmoved head says why", async () => {
  const { replies } = await play({
    fail: { createCommit: new GitHubError(200, "Protected branch") },
  });
  assert.match(replies[0], /GitHub refused the commit/);
  assert.match(replies[0], /Protected branch/);
});

test("a commit with no answer is not called uncommitted", async () => {
  const { replies } = await play({
    fail: { createCommit: new GitHubError(502, "bad gateway") },
  });
  assert.match(replies[0], /cannot tell whether/);
  assert.ok(!/nothing was committed/i.test(replies[0]));
});

test("an unexpected error says nothing was committed", async () => {
  const { replies } = await play({
    fail: { artifacts: new GitHubError(500, "boom") },
  });
  assert.deepEqual(replies, [
    "The bot could not finish: nothing was committed.",
  ]);
});

test("a failed reply after the commit is only logged", async () => {
  const { commits, calls, error } = await play({
    fail: { createComment: new GitHubError(502, "no") },
  });
  assert.equal(commits.length, 1);
  assert.equal(error, undefined);
  assert.equal(calls.filter((c) => c === "createComment").length, 1);
});

test("a failed refusal is followed by one short reply", async () => {
  const { calls, error } = await play({
    head: { sha: MOVED },
    fail: { createComment: new GitHubError(502, "no") },
  });
  assert.equal(error, undefined);
  assert.equal(calls.filter((c) => c === "createComment").length, 2);
});

test("an error before the permission check stays silent", async () => {
  const { replies, error } = await play({
    fail: { collaboratorPermission: new GitHubError(500, "boom") },
  });
  assert.deepEqual(replies, []);
  assert.ok(error instanceof GitHubError);
});

const verdict = (...block: string[]) => ({
  user: { login: BOT },
  body: [
    "<!-- soothfast-verdict -->",
    "<!-- soothfast-accept -->",
    ...block,
    "<!-- /soothfast-accept -->",
    "<!-- soothfast-accept -->",
    "```text",
    "/soothfast accept 0000000 spoof",
    "```",
    "<!-- /soothfast-accept -->",
  ].join("\n"),
});
const fenced = (head: string, ...lines: string[]) => [
  "```text",
  `/soothfast accept ${head} ${"a".repeat(32)}`,
  ...lines,
  "reason: ",
  "```",
];
const bare = { body: "/soothfast accept" };

test("a bare command repeats the offered command", async () => {
  const block = ["### Accept", ...fenced(HEAD.slice(0, 12), "gate pkg::b")];
  const { replies, commits } = await play({
    ...bare,
    comments: [verdict(...block)],
  });
  assert.equal(commits.length, 0);
  assert.match(replies[0], /gate pkg::b\nreason:\n```$/);
  assert.ok(!replies[0].includes("### Accept"));
});

test("a bare command offers the docs lines too", async () => {
  const block = [...fenced(HEAD.slice(0, 12)), "docs a::one", "docs a::two"];
  const { replies } = await play({ ...bare, comments: [verdict(...block)] });
  assert.match(replies[0], /docs a::one\ndocs a::two/);
});

test("a bare command finds nothing for another head", async () => {
  const offered = verdict(...fenced(HEAD.slice(0, 12), "gate pkg::b"));
  for (const comments of [
    [],
    [{ ...offered, user: { login: "mallory" } }],
    [verdict(...fenced(MOVED.slice(0, 12), "gate pkg::b"))],
    [verdict(...fenced(HEAD.slice(0, 12)))],
    [verdict("no command")],
  ]) {
    const { replies } = await play({ ...bare, comments });
    assert.match(replies[0], /nothing to accept at commit `aaaaaaaaaaaa` yet/);
  }
});

test("the longest commit path stays far under 50 subrequests", async () => {
  const { calls } = await play({
    head: fork,
    pr: { maintainer_can_modify: true },
    fail: { createCommit: new GitHubError(200, "no") },
  });
  // The app slug is one more, and the artifact download is two.
  assert.equal(calls.length + 2, 17);
});
