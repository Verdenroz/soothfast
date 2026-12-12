import type { PullRequest } from "./github.ts";
import type { Run } from "./labels.ts";

export const HELD_MERGE = "<!-- soothfast-stack-merge -->";
export const HELD_UPDATE = "<!-- soothfast-stack-update -->";

// A layer is a pull request whose base is another open pull request's head in
// this repository, or one GitHub lists in a stack bound for the default branch.
export async function parentBranch(
  run: Run,
  pr: PullRequest,
): Promise<string | undefined> {
  if (pr.stack) {
    return pr.stack.base.ref === run.defaultBranch ? pr.base.ref : undefined;
  }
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
