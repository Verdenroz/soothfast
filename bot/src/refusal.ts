import type { GitHubError, PullRequest } from "./github.ts";

export const MERGE_REFUSED = "<!-- soothfast-merge-refused -->";
export const UPDATE_REFUSED = "<!-- soothfast-update-refused -->";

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

export const mergeRefusedText = (label: string, sha: string, e: GitHubError) =>
  `GitHub refused to merge commit ${sha} for soothfast-bot: ${reason(e)}. To try again once that is resolved, remove \`${label}\` and add it back.`;

export const updateRefusedText = (
  defaultBranch: string,
  sha: string,
  e: GitHubError,
) =>
  `GitHub refused to merge \`${defaultBranch}\` into this branch at commit ${sha} for soothfast-bot: ${reason(e)}. Merge \`${defaultBranch}\` into the branch by hand and push.`;

export const closedToEditsText = (defaultBranch: string) =>
  `This pull request comes from a fork and does not allow edits by maintainers, so soothfast-bot cannot update it. Its author can tick "Allow edits by maintainers", after which the label has to be removed and added back, or merge \`${defaultBranch}\` into the branch and push.`;
