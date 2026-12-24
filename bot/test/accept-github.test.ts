import assert from "node:assert/strict";
import test from "node:test";
import { GitHubError, githubApi } from "../src/github.ts";

const SIGNED = "https://blob.test/zip?sig=s3cret";

function recording(...responses: Response[]) {
  const requests: { url: string; init: RequestInit }[] = [];
  const fetchFn = async (url: unknown, init: RequestInit = {}) => {
    requests.push({ url: String(url), init });
    return responses.shift() ?? new Response("{}", { status: 500 });
  };
  return { api: githubApi(fetchFn as typeof fetch), requests };
}

const redirect = (location = SIGNED) =>
  new Response(null, { status: 302, headers: { location } });
const header = (init: RequestInit, name: string) =>
  new Headers(init.headers).get(name);

test("artifacts are listed by exact name", async () => {
  const artifact = { id: 1, name: "n" };
  const { api, requests } = recording(
    Response.json({ total_count: 1, artifacts: [artifact] }),
  );
  assert.deepEqual(await api.artifacts("acme/w", "a b", "t"), [artifact]);
  assert.equal(
    requests[0].url,
    "https://api.github.com/repos/acme/w/actions/artifacts?name=a%20b&per_page=100",
  );
});

test("a download follows the redirect by hand without the token", async () => {
  const { api, requests } = recording(redirect(), new Response("zipped"));
  const bytes = await api.artifactZip("acme/w", 7, 100, "ghs_x");
  assert.equal(new TextDecoder().decode(bytes), "zipped");
  assert.equal(
    requests[0].url,
    "https://api.github.com/repos/acme/w/actions/artifacts/7/zip",
  );
  assert.equal(header(requests[0].init, "authorization"), "Bearer ghs_x");
  assert.equal(requests[0].init.redirect, "manual");
  assert.equal(requests[1].url, SIGNED);
  assert.equal(header(requests[1].init, "authorization"), null);
  assert.equal(requests[1].init.redirect, "manual");
});

test("a download over the cap is not returned", async () => {
  const { api } = recording(redirect(), new Response("x".repeat(101)));
  assert.equal(await api.artifactZip("acme/w", 7, 100, "t"), undefined);
});

test("a download refuses a redirect that is not https", async () => {
  const { api, requests } = recording(redirect("http://blob.test/zip"));
  await assert.rejects(api.artifactZip("acme/w", 7, 100, "t"), GitHubError);
  assert.equal(requests.length, 1);
});

test("a download that is refused raises its status", async () => {
  for (const responses of [
    [Response.json({ message: "no" }, { status: 403 })],
    [redirect(), new Response("expired", { status: 403 })],
    [redirect(), redirect()],
  ]) {
    const { api } = recording(...responses);
    await assert.rejects(api.artifactZip("acme/w", 7, 100, "t"), GitHubError);
  }
});

const commit = {
  repository: "acme/w",
  branch: "feature",
  expectedHead: "a".repeat(40),
  headline: "chore: accept 1 regression",
  body: "- gate a",
  files: [{ path: "p", content: "é\n" }],
};

test("a commit is one mutation bound to the expected head", async () => {
  const made = { oid: "b".repeat(40), url: "https://github.com/c" };
  const { api, requests } = recording(
    Response.json({ data: { createCommitOnBranch: { commit: made } } }),
  );
  assert.deepEqual(await api.createCommit(commit, "ghs_w"), made);
  const { variables } = JSON.parse(String(requests[0].init.body));
  assert.deepEqual(variables.input, {
    branch: { repositoryNameWithOwner: "acme/w", branchName: "feature" },
    expectedHeadOid: commit.expectedHead,
    message: { headline: commit.headline, body: commit.body },
    fileChanges: {
      additions: [
        { path: "p", contents: Buffer.from("é\n").toString("base64") },
      ],
    },
  });
});

test("a GraphQL error means no commit", async () => {
  const { api } = recording(
    Response.json({ errors: [{ message: "Expected branch to point to x" }] }),
  );
  await assert.rejects(api.createCommit(commit, "t"), {
    status: 200,
    message: "Expected branch to point to x",
  });
});
