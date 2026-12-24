import type { Artifact, GitHubApi, PullRequest } from "./github.ts";
import { sha256 } from "./lockfiles.ts";
import { decideRun } from "./policy.ts";
import { parseProposal, type Proposal } from "./proposal.ts";
import { Refusal, short } from "./replies.ts";
import type { AcceptWork } from "./webhook.ts";
import { readOnlyEntry } from "./zip.ts";

const ZIP_MAX = 256 * 1024;
const PROPOSAL_MAX = 1024 * 1024;

export interface Source {
  github: GitHubApi;
  token: string;
  work: AcceptWork;
}

async function newestArtifact(
  { github, token, work }: Source,
  name: string,
  head: string,
): Promise<Artifact & { workflow_run: { id: number } }> {
  const found = await github.artifacts(work.target.repository, name, token);
  const [newest] = found
    .filter(
      (a): a is Artifact & { workflow_run: { id: number; head_sha: string } } =>
        a.name === name && !a.expired && a.workflow_run?.head_sha === head,
    )
    .sort((a, b) => b.created_at.localeCompare(a.created_at));
  if (!newest)
    throw new Refusal(
      `No unexpired artifact \`${name}\` was uploaded for commit \`${short(head)}\`. Re-run the checks and use the command from the new verdict comment.`,
    );
  return newest;
}

async function download(source: Source, artifact: Artifact) {
  const { github, token, work } = source;
  const zip =
    artifact.size_in_bytes > ZIP_MAX
      ? undefined
      : await github.artifactZip(
          work.target.repository,
          artifact.id,
          ZIP_MAX,
          token,
        );
  if (!zip) throw new Refusal("The artifact is too large.");
  return readOnlyEntry(zip, "proposal.json", PROPOSAL_MAX);
}

/**
 * The proposal a `pull_request` run of this pull request uploaded for its
 * head, byte for byte the one the command's checksum names.
 */
export async function proposalFor(
  source: Source,
  pr: PullRequest,
  checksum: string,
): Promise<Proposal> {
  const { github, token, work } = source;
  const { repository, repositoryId } = work.target;
  const name = `soothfast-accept-${checksum}`;
  const artifact = await newestArtifact(source, name, pr.head.sha);
  const run = await github.workflowRun(
    repository,
    artifact.workflow_run.id,
    token,
  );
  const decision = decideRun(run, repositoryId, pr.head.sha, pr);
  if (!decision.ok)
    throw new Refusal(`The artifact cannot be used: ${decision.reason}.`);
  const content = await download(source, artifact);
  if ((await sha256(content)).slice(0, 32) !== checksum)
    throw new Refusal(
      "`proposal.json` does not have the checksum in the command.",
    );
  const proposal = parseProposal(content);
  if (proposal.pull_request !== work.number || proposal.head !== pr.head.sha)
    throw new Refusal("The proposal is for another pull request or commit.");
  return proposal;
}
