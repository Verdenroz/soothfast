import { offeredCommand, parseCommand, type Accept } from "./command.ts";
import { parseBotConfig } from "./config.ts";
import { proposalFor, type Source } from "./evidence.ts";
import {
  GitHubError,
  mintRefused,
  type GitHubApi,
  type PullRequest,
} from "./github.ts";
import { WRITE_PERMISSIONS } from "./labels.ts";
import { docsFile, gateFile, type LockFile } from "./lockfiles.ts";
import type { Proposal } from "./proposal.ts";
import {
  Refusal,
  byHandText,
  commitMessage,
  offerText,
  refusalText,
  short,
  successText,
  type Accepted,
} from "./replies.ts";
import type { AcceptWork } from "./webhook.ts";

interface App {
  github: GitHubApi;
  jwt: string;
  botLogin: string;
  now: number;
}

interface Context extends Source {
  app: App;
  // "unknown" while GitHub has the mutation and has not answered it.
  commit: "none" | "unknown" | "done";
}

const CHECK_TOKEN = {
  contents: "read",
  pull_requests: "write",
  actions: "read",
};
const REPLY_TOKEN = { pull_requests: "write" };
const COMMIT_TOKEN = { contents: "write" };

const VERDICT = "<!-- soothfast-verdict -->";
const LOCK_PATH = /^soothfast\.lock\.d\/(gate|docs)\/[A-Za-z0-9._%@-]+$/;

const MISSING_GRANT = new Refusal(
  "`/soothfast accept` needs the soothfast-bot App to be granted Actions: Read-only on this repository. Approve the request in the App's installation settings, then comment again.",
);

const mint = (
  app: App,
  { target }: AcceptWork,
  permissions: Record<string, string>,
) =>
  app.github.mintToken(
    target.installation,
    target.repositoryId,
    permissions,
    app.jwt,
  );

const revoke = (github: GitHubApi, token: string) =>
  github.revoke(token).catch((e: unknown) => console.error("revoke failed", e));

/** Act on one `/soothfast accept` comment and reply to it. */
export async function accept(work: AcceptWork, app: App): Promise<void> {
  const granted = await mint(app, work, CHECK_TOKEN).catch((e: unknown) =>
    mintRefused(e) ? undefined : Promise.reject(e),
  );
  const { token } = granted ?? (await mint(app, work, REPLY_TOKEN));
  const { github } = app;
  try {
    const level = await github.collaboratorPermission(
      work.target.repository,
      work.login,
      token,
    );
    // No reply, so that nobody without write access can make the bot post.
    if (!WRITE_PERMISSIONS.includes(level)) {
      console.log(
        `${work.target.repository}#${work.number}: ignoring accept from ${work.login} (${level})`,
      );
      return;
    }
    const context: Context = { app, github, token, work, commit: "none" };
    await answer(context, granted !== undefined);
  } finally {
    await revoke(github, token);
  }
}

async function answer(context: Context, granted: boolean): Promise<void> {
  const { github, token, work } = context;
  const post = (body: string) =>
    github.createComment(work.target.repository, work.number, body, token);
  try {
    await post(granted ? await respond(context) : refusalText(MISSING_GRANT));
  } catch (e) {
    console.error(
      `${work.target.repository}#${work.number}: accept failed, commit ${context.commit}`,
      e,
    );
    if (context.commit === "done") return;
    const text =
      context.commit === "none"
        ? "The bot could not finish: nothing was committed."
        : "The bot could not finish and cannot tell whether the commit went through. Check the branch.";
    await post(text).catch((f: unknown) => console.error("reply failed", f));
  }
}

async function respond(context: Context): Promise<string> {
  try {
    return await decide(context);
  } catch (e) {
    if (e instanceof Refusal) return refusalText(e);
    throw e;
  }
}

async function decide(context: Context): Promise<string> {
  const { github, token, work } = context;
  await requireEnabled(context);
  const command = parseCommand(work.body);
  if (command.kind === "malformed") throw new Refusal(`${command.problem}.`);
  const pr = await github.pullRequest(
    work.target.repository,
    work.number,
    token,
  );
  return command.kind === "bare"
    ? offer(context, pr)
    : apply(context, pr, command);
}

async function requireEnabled({ github, token, work }: Context) {
  const { repository, defaultBranch } = work.target;
  const toml = await github.fileContents(
    repository,
    "soothfast.toml",
    defaultBranch,
    token,
  );
  const parsed = parseBotConfig(toml ?? "");
  if (!parsed.ok)
    throw new Refusal(
      `soothfast.toml on \`${defaultBranch}\` has an unreadable \`[bot]\` table.`,
      parsed.reason,
    );
  if (!parsed.config.accept)
    throw new Refusal(
      `\`/soothfast accept\` is off here. Set \`accept = true\` under \`[bot]\` in soothfast.toml on \`${defaultBranch}\` to turn it on.`,
    );
}

/** What the bot's own verdict comment offers for the head of `pr`. */
async function offered({ app, github, token, work }: Context, pr: PullRequest) {
  const comments = await github.listComments(
    work.target.repository,
    work.number,
    token,
  );
  const verdict = comments.find(
    (c) => c.user?.login === app.botLogin && c.body.startsWith(VERDICT),
  );
  return verdict && offeredCommand(verdict.body, pr.head.sha);
}

async function offer(context: Context, pr: PullRequest): Promise<string> {
  const found = await offered(context, pr);
  return found
    ? offerText(found.command, found.docs)
    : `There is nothing to accept at commit \`${short(pr.head.sha)}\` yet.`;
}

async function apply(
  context: Context,
  pr: PullRequest,
  command: Accept,
): Promise<string> {
  requireHead(context.work, pr, command.head);
  // A pull request's output can print a command for a proposal nobody was shown.
  if ((await offered(context, pr))?.checksum !== command.checksum)
    throw new Refusal(
      "soothfast-bot's verdict comment does not offer this proposal. Comment `/soothfast accept` alone to get the command it does offer.",
    );
  const proposal = await proposalFor(context, pr, command.checksum);
  const accepted = select(proposal, command);
  if (isFork(context.work, pr)) requireChecked(accepted);
  if (accepted.docs.length > 0) await requireMigrated(context, pr.head.sha);
  const files = await lockFiles(accepted, command.reason, context.app.now);
  return commit(context, pr, accepted, command.reason, files);
}

function requireHead(
  { target }: AcceptWork,
  pr: PullRequest,
  head: string,
): void {
  if (pr.state !== "open") throw new Refusal("The pull request is not open.");
  if (!pr.head.sha.startsWith(head))
    throw new Refusal(
      `The head is now \`${short(pr.head.sha)}\`, not \`${head}\`. Use the command from the verdict for this commit.`,
    );
  if (
    pr.head.repo?.full_name === target.repository &&
    pr.head.ref === target.defaultBranch
  )
    throw new Refusal("The bot never commits to the default branch.");
}

function select(proposal: Proposal, command: Accept): Accepted {
  const missing: string[] = [];
  const pick = <T extends { item: string }>(
    kind: string,
    entries: T[],
    names: string[],
  ) => {
    const byItem = new Map(entries.map((e) => [e.item, e]));
    return names.flatMap((name) => {
      const entry = byItem.get(name);
      if (!entry) missing.push(`${kind} ${name}`);
      return entry ? [entry] : [];
    });
  };
  const gate = pick("gate", proposal.gate, command.gate);
  const docs = pick("docs", proposal.docs, command.docs);
  if (missing.length > 0)
    throw new Refusal(
      "Some items are not in the proposal.",
      missing.join("\n"),
    );
  return { gate, docs };
}

const isFork = ({ target }: AcceptWork, pr: PullRequest) =>
  pr.head.repo?.full_name !== target.repository;

// The gate never compares a walltime reference with a later run, so a fork's
// claim about one would go unchecked.
function requireChecked({ gate }: Accepted): void {
  const walltime = gate.filter((e) => "walltime_median_ns" in e.metrics);
  if (walltime.length > 0)
    throw new Refusal(
      "Walltime measured by a fork's own run cannot be accepted from a comment. Run `cargo soothfast gate accept` on the branch.",
      walltime.map((e) => `gate ${e.item}`).join("\n"),
    );
}

async function requireMigrated(
  { github, token, work }: Context,
  head: string,
): Promise<void> {
  const lock = await github.fileContents(
    work.target.repository,
    "soothfast.lock",
    head,
    token,
  );
  let version: unknown;
  try {
    version = JSON.parse(lock ?? "")?.version;
  } catch {
    version = undefined;
  }
  if (version !== 3)
    throw new Refusal(
      "`soothfast.lock` at this commit is not version 3: run `cargo soothfast docs migrate` and push it first.",
    );
}

async function lockFiles(
  { gate, docs }: Accepted,
  reason: string,
  now: number,
): Promise<LockFile[]> {
  const justification = { accepted_unix: now, text: reason };
  const files = [
    ...(await Promise.all(gate.map((e) => gateFile(e, justification)))),
    ...docs.map(docsFile),
  ];
  const stray = files.find((file) => !LOCK_PATH.test(file.path));
  if (stray) throw new Error(`not a lock file path: ${stray.path}`);
  return files;
}

async function commit(
  context: Context,
  pr: PullRequest,
  accepted: Accepted,
  reason: string,
  files: LockFile[],
): Promise<string> {
  const { app, github, work } = context;
  // decideRun has matched the run's head repository, so there is one.
  const repository = pr.head.repo!.full_name;
  const fork = isFork(work, pr);
  if (fork && !pr.maintainer_can_modify)
    return byHandText("This fork does not allow edits from maintainers", files);
  const { token } = await mint(app, work, COMMIT_TOKEN);
  try {
    context.commit = "unknown";
    const made = await github.createCommit(
      {
        repository,
        branch: pr.head.ref,
        expectedHead: pr.head.sha,
        ...commitMessage(accepted, reason, work.login),
        files,
      },
      token,
    );
    context.commit = "done";
    return successText(made, accepted);
  } catch (e) {
    // A 5xx or a dropped connection may hide a commit that went through.
    if (!(e instanceof GitHubError) || e.status >= 500) throw e;
    context.commit = "none";
    return notCommitted(context, pr, fork ? files : undefined, e.message);
  } finally {
    await revoke(github, token);
  }
}

// GitHub does not say how it reports a stale head, so read the head again.
async function notCommitted(
  { github, token, work }: Context,
  pr: PullRequest,
  forked: LockFile[] | undefined,
  message: string,
): Promise<string> {
  const live = await github.pullRequest(
    work.target.repository,
    work.number,
    token,
  );
  if (live.head.sha !== pr.head.sha)
    throw new Refusal(
      `The head moved to \`${short(live.head.sha)}\` while committing.`,
    );
  if (forked)
    return byHandText("GitHub refused the commit to the fork", forked, message);
  throw new Refusal("GitHub refused the commit.", message);
}
