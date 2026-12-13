import type { AsyncMerge, PullRequest } from "./github.ts";
import type { Run } from "./labels.ts";

export const STACK_MERGE = "<!-- soothfast-stack-merge -->";
export const HELD_UPDATE = "<!-- soothfast-stack-update -->";
export const UPDATE_CONFLICT = "<!-- soothfast-update-conflict -->";

const HELD_AT = /^<!-- held (\S+) at (\S+) -->$/m;

// A layer is a pull request whose base is another open pull request's head in
// this repository, or one GitHub lists in a stack bound for the default branch.
export async function parentBranch(
  run: Run,
  pr: PullRequest,
): Promise<string | undefined> {
  if (pr.stack)
    return pr.stack.base.ref === run.defaultBranch ? pr.base.ref : undefined;
  const parents = await run.github.openPullRequestsFrom(
    run.repository,
    pr.base.ref,
    run.token,
  );
  return parents.length > 0 ? pr.base.ref : undefined;
}

export async function note(
  run: Run,
  number: number,
  marker: string,
  text: string,
): Promise<void> {
  const { github, repository, token } = run;
  const body = `${marker}\n${text}`;
  const mine = await ownComment(run, number, marker);
  if (mine?.body === body) return;
  if (mine) await github.updateComment(repository, mine.id, body, token);
  else await github.createComment(repository, number, body, token);
}

async function ownComment(run: Run, number: number, marker: string) {
  const comments = await run.github.listComments(
    run.repository,
    number,
    run.token,
  );
  return comments.find(
    (c) =>
      run.botLogin !== undefined &&
      c.user?.login === run.botLogin &&
      c.body.startsWith(marker),
  );
}

export const heldText = (
  label: string,
  sha: string,
  parent: string,
  defaultBranch: string,
) =>
  [
    `<!-- held ${label} at ${sha} -->`,
    `This pull request targets \`${parent}\`, so \`${label}\` waits. soothfast-bot queues the merge once it targets \`${defaultBranch}\`, for commit ${sha} only. A push before then means applying the label again.`,
  ].join("\n");

export const heldUpdateText = (
  label: string,
  parent: string,
  defaultBranch: string,
) =>
  `This pull request targets \`${parent}\`, so \`${label}\` does nothing yet: the stack tooling (\`gh stack sync\` or \`gh stack rebase\`) keeps the layers on top of each other. Once it targets \`${defaultBranch}\`, soothfast-bot acts on the label as usual.`;

export async function heldAt(
  run: Run,
  number: number,
): Promise<{ label: string; sha: string } | undefined> {
  const held = await ownComment(run, number, STACK_MERGE);
  const match = HELD_AT.exec(held?.body ?? "");
  return match ? { label: match[1], sha: match[2] } : undefined;
}

export const movedText = (label: string, sha: string, head: string) =>
  `\`${label}\` was applied to commit ${sha}, and the branch is now at ${head}, so soothfast-bot did not queue the merge. Apply the label again to merge this commit.`;

export const conflictText = (defaultBranch: string) =>
  `This pull request now targets \`${defaultBranch}\` and conflicts with it, so soothfast-bot could not update it. Merge \`${defaultBranch}\` into the branch by hand and push.`;

export function stackMergeText(
  label: string,
  sha: string,
  result: AsyncMerge,
): string {
  const fallback = `apply \`${label}\` again once they pass, or land the stack with \`gh stack merge\``;
  switch (result.status) {
    case "pending":
      return `GitHub cannot queue auto-merge on a pull request in a stack, so soothfast-bot asked GitHub to merge this layer at commit ${sha} now. GitHub checks the branch rules when the merge runs. If this pull request stays open, a rule failed, usually a required check still running: ${fallback}.`;
    case "failed":
      return `GitHub refused to merge this layer at commit ${sha} (${result.details.message}). If the required checks had not finished, ${fallback}.`;
    default:
      return `GitHub's stack merge API refused this layer (${result.details.message}). Land the stack with \`gh stack merge\`.`;
  }
}
