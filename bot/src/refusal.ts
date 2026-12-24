import type { GitHubError, PullRequest } from "./github.ts";

export const MERGE_REFUSED = "<!-- soothfast-merge-refused -->";
export const UPDATE_REFUSED = "<!-- soothfast-update-refused -->";

interface Branch {
  defaultBranch: string;
  workflows?: boolean;
}

export const fromFork = (pr: PullRequest) =>
  pr.head.repo?.full_name !== pr.base.repo.full_name;

// The pull request list leaves maintainer_can_modify out, and it is false on
// every pull request that is not from a fork.
export const closedToEdits = (pr: PullRequest) =>
  fromFork(pr) && pr.maintainer_can_modify === false;

// GitHub's message can name the pull request's branch, which its author picks.
const reason = (e: GitHubError) => {
  const text = e.message.replace(/[`\s]+/g, " ").trim();
  return `\`${text || `HTTP ${e.status}`}\``;
};

// GitHub answers with either wording when the token lacks workflows. A token
// that has it can still be refused, so the advice does not promise a cause.
const lacksPermission = (e: GitHubError) =>
  /not accessible by integration|without `?workflows`? permission/i.test(
    e.message,
  );

function forkAdvice(run: Branch, pr: PullRequest, e: GitHubError): string {
  if (!fromFork(pr) || !lacksPermission(e)) return "";
  const need = `GitHub lets an App merge or update a fork whose branch lacks workflow changes from \`${run.defaultBranch}\` only with the Workflows permission`;
  return run.workflows
    ? ` ${need}. The App holds it here, so bring the branch up to date with \`${run.defaultBranch}\` or merge by hand.`
    : ` ${need}, which it does not hold here. Approve that permission in the App's installation settings, or bring the branch up to date with \`${run.defaultBranch}\`.`;
}

export const mergeRefusedText = (
  run: Branch,
  pr: PullRequest,
  label: string,
  e: GitHubError,
) =>
  `GitHub refused to merge commit ${pr.head.sha} for soothfast-bot: ${reason(e)}.${forkAdvice(run, pr, e)} To try again once that is resolved, remove \`${label}\` and add it back.`;

export const updateRefusedText = (
  run: Branch,
  pr: PullRequest,
  e: GitHubError,
) =>
  `GitHub refused to merge \`${run.defaultBranch}\` into this branch at commit ${pr.head.sha} for soothfast-bot: ${reason(e)}.${forkAdvice(run, pr, e) || ` Merge \`${run.defaultBranch}\` into the branch by hand and push.`}`;

export const closedToEditsText = (defaultBranch: string) =>
  `This pull request comes from a fork and does not allow edits by maintainers, so soothfast-bot cannot update it. Its author can tick "Allow edits by maintainers", after which the label has to be removed and added back, or merge \`${defaultBranch}\` into the branch and push.`;
