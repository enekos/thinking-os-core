# Begira

Read a GitHub pull request beside a conversation or in a terminal of its own.
The header groups the title, author, branches, age and labels. Two rows below
it stay visible as you scroll into the description and diff. The first is a
track of what stands between the PR and its merge: CI, threads, review and
merge. While checks run, the CI end of the track fills up and moves. The
second lists the [next steps](#next-steps), most urgent first. Click the PR number or press `o` to open
the current PR on GitHub. Press `f` or click a file heading to see changed
paths with per-file totals. The age turns gold after two weeks. Wide panes
also say when the PR was last updated, merged or closed. Click the repository name or press `B` for that
repository's [dashboard](#repository-dashboard). `q` returns to the PR.

Click a gate on the track, a next step, labels, diagrams and shortcut labels to open
their controls. Click a file, review or timeline row to open it. Click
**Esc back** to return. The mouse wheel scrolls the active view.

## Standalone

Use a Unix terminal and GitHub CLI authenticated with `gh auth login`.
Download the `begira-` archive for Linux x86_64 or macOS Apple Silicon from
[GitHub Releases](https://github.com/enekos/thinking-os-core/releases/latest).
Verify its SHA-256 against `SHA256SUMS`, unpack it and run `./begira demo`
from the extracted directory. You can copy `begira` to a directory on your
`PATH`. The optional Rex listener has its own setup.

To build from source, use Rust 1.89 or newer. From the root of thinking-os-core, run

```sh
cargo install --locked --path begira
begira demo
begira https://github.com/enekos/thinking-os-core/pull/18
begira 'enekos/thinking-os-core#18' 'enekos/thinking-os-core#19'
begira timeline enekos/thinking-os-core#18
begira 18  # inside the corresponding checkout
```

The demo works offline and keeps edits in memory. In a shell that captures
input or output, `begira demo` prints a static preview and exits. Run it in
a terminal pane to use keyboard and mouse controls.

For real PRs, Begira reads
GitHub metadata, reviews, CI and patch data independently through your
`gh` account. Opening a PR never changes it. Begira asks for confirmation
before changing draft status, merging, sending review requests, resolving or
reopening threads, or publishing approvals, labels or description changes.

In the PR reader, click the **Open** or **Draft** badge or press `D`.
Press `y` to confirm or Esc to cancel. Begira checks the PR status and head
commit again before making the change. Draft PRs cannot merge. Marking a PR
ready for review can notify reviewers. This leaves pending review comments
alone. Closed and merged PRs cannot switch draft status.

| Key | Action |
| --- | --- |
| `j` / `k`, arrows, mouse wheel | Scroll |
| Space / `b`, Page Down / Page Up | Move by a page |
| `g` / `G` | Jump to the start or end |
| `d` | Jump between description and diff |
| `o` or click the PR number | Open this PR in the browser |
| `B` or click the repository name | Open the repository's PRs, deployments and tags |
| Double-click a diff line | Write a private inline comment and start or extend a pending review |
| `R` | Preview and submit your pending review from the reader or comments list |
| `D` or click Open / Draft | Convert to draft or mark ready for review |
| `M` | Merge the current PR or see what is blocking it |
| `m` | Expand a Mermaid diagram in the description or draft preview |
| `f` | Pick a file with arrows or `j` / `k`, then Enter |
| `n` / `p` | Next or previous file |
| `c` | List PR reviews and inline threads, unresolved first. Press Enter to open one |
| `t` | Open the timeline from the PR or comments panel |
| `a` | Approve the PR from the reader or the `c` comments panel |
| `u` / `U` | Jump to the next or previous unresolved thread |
| `x` | Resolve or reopen the selected inline thread |
| `i` | Inspect CI checks on the latest commit |
| `l` | Search repository labels and add one |
| `e` | Edit the PR description in Neovim |
| `]` / `[`, right / left arrows | Next or previous PR |
| `r` | Fetch the current PR again |
| `?`, Esc, `q` | Show help, dismiss a panel, or quit |

## Diagrams and code

Begira renders fenced `mermaid` blocks locally in the PR description and in
the preview after editing. Flowcharts, sequence diagrams, class diagrams,
state diagrams, entity relationships and pie charts are supported. Pie
charts use horizontal bars. Complex layouts and colors can differ from
GitHub. Horizontal flowcharts can turn vertically to fit a narrow pane.

Press `m` to focus the first visible diagram. Use the arrow keys or
`h j k l` to pan, `n` / `p` to switch diagrams and `s` to inspect the source.
Esc returns to your previous scroll position. Layout runs in a separate
local process with a two-second deadline. Begira tries the first eight
diagrams, up to 8 KiB and 160 lines each. Unsupported, oversized or failed
layouts fall back to source text.

Diffs use file names and extensions to highlight code. Fenced code in
descriptions, drafts and review threads uses the language after the opening
fence. Svelte, Vue and Astro files switch between markup, TypeScript and
styles at their `<script>` and `<style>` tags or `---` fences. A hunk that
starts inside a block has no tag to go by, so Begira guesses line by line
until one appears. zin and Lean have their own rules. Handlebars-style
templates, `Dockerfile.dev`, `.env.local`, `tsconfig.json`, lockfiles,
`.rhai`, `.avsc`, `.mdx` and similar names use the closest language.
Added and removed lines keep their backgrounds. Lines over 2 KiB and
unrecognized languages use plain text. The browser shortcut uses `open` on
macOS and `xdg-open` on Linux. In the demo it shows the example URL locally.

## Timeline and follow-up reviews

Press `t` in the reader or comments panel, or `T` on a selected dashboard PR.
You can also run `begira timeline <PR>` with a URL, repository reference, or
local PR number. The list shows the newest events first, using UTC commit
dates, submission times, and comment publication times.

Each inline comment and reply shows the thread's **current** GitHub state.
A new commit or outdated line leaves an open thread open until someone
resolves it. The header counts each thread once. General PR comments and
review summaries have no resolution state. The summary compares the most
recent human review with the current head. After a force push, the reviewed
commit may be missing, so Begira shows **Different revision**.

| Key | Action |
| --- | --- |
| `j` / `k`, arrows, mouse wheel | Move between events |
| `g` / `G` | Follow the newest event or jump to the oldest |
| `u` / `U` | Cycle through open threads, skipping replies |
| Space | Read the full event, including who resolved a thread when available |
| Enter | Jump to the thread in the diff, open a review, or read the event |
| `x` | Resolve or reopen the selected comment's thread |
| `R` | Choose a previous human reviewer on your own open, non-draft PR |
| `r` / Esc | Refresh in place or go back |

Use the arrows to select a reviewer and press `y` to send a GitHub review
request. Esc cancels. Begira excludes bots and pending requests, shows how
many threads are open, and checks for a changed head before sending.
Review requests are disabled when the timeline is stale or incomplete.
GitHub supplies up to 100 comments per thread in this view. Press `o` to
inspect a longer thread on GitHub.

## Next steps

The row under the track says what is left before a merge and which key opens
it, for example **Answer 2 unresolved threads u**. Steps that do not fit are
counted as **+2**. Press `M` for the full merge status. On your own PR the
steps are instructions: fix failed checks, answer threads, close out outdated
ones, mark it ready or get an approval. On someone else's PR the first step is
your review if you have not left one, and the rest describe what the author
still has open. **Ready to merge** means nothing is left.

## Review and CI

**PR reviews** shows the text reviewers submit for the whole PR, newest first,
between the description and the diff. Press `c` and choose a review with Enter
to read a long comment in full. A GitHub link ending in
`#pullrequestreview-…` opens that review directly in Begira, including when
Rex already has the PR open.

The track counts unresolved **threads** once, even when they have several
replies. Human and CodeRabbit comments appear directly below the relevant added,
removed or unchanged line. Click a folded thread's header or open it with `c`.
The file picker shows the unresolved count for each file in the patch. Feedback
on lines missing from the patch is listed under **Outside the current diff**.

Threads come in three looks. **● Unresolved** has a gold card on the code it is
about. **◌ Outdated** is still unresolved, but a later push changed its lines.
It has a violet card with a broken edge under **Outdated threads**, with the
last lines of the original code. Outdated threads have their own count and
still need someone to resolve them on GitHub. **✓ Resolved** folds into one row
with its author and first line.

Click **Resolve** underneath a thread, or select it with `u`, in the reviews
list or in the timeline and press `x`. Check the file, line and replies, then
click **y Resolve** or press `y`. Esc cancels. The same controls let you
**Reopen** a resolved thread. Begira shows these actions when your GitHub
account has permission. Resolving a reply resolves the entire thread.

The CI indicator combines check runs and commit statuses. It shows the number
of failures when a check fails, progress while checks run, or **CI passed**. Narrow panes show a shorter status. **No runs** means
GitHub has reported no checks on the latest commit. **Unavailable** means the
query failed. Press `i` for individual results, with failures first.

Each live reader refreshes its current PR every 60 seconds, even in an
unfocused pane or after CI finishes. The title, description, labels, diff,
inline threads, PR reviews and checks stay visible during the refresh.
The timeline joins the same refresh cycle after you first open it.
Begira keeps the last successful data for any failed request and warns
when cached data is on screen. Updates wait while you edit the description
or add a label. Press `r` for a manual reload. The demo stays offline.

Begira reads up to 100 comments per thread and flags any remaining replies.
GitHub responses are limited to 2 MiB of metadata, 8 MiB each for review bodies,
threads, checks and patch data, and 40,000 rows before the diff is cut off. If GitHub
refuses a large diff, the review threads are still available.

## Merge a PR

Click the merge status or press **M** in the reader. **Mergeable** means
GitHub allows a direct merge. Begira shows a warning when optional checks
are still running or have failed. **Merge blocked** gives a reason, such as
conflicts, missing approvals or a failed required check. Press **M** for
the full explanation in a narrow pane, **i** for individual checks or **o**
for branch rules and merge queues on GitHub. If the status is unknown or
cached, press **r** to refresh.

For a mergeable PR, verify the target branch and commit. Begira starts
with GitHub’s preferred method when available. Press **Tab**, use the
left and right arrows or click the method to cycle through squash, merge
commit and rebase where supported. **Esc** cancels. Only **y** or a click
on **y Merge** confirms. Begira rechecks eligibility and the target
branch, then asks GitHub to merge that exact head commit. A push or a
new blocker stops the merge. The demo only changes its local preview.

## Comment on a diff and submit a review

1. Double-click an added, deleted or unchanged line. The comment box opens
   beside the highlighted code and shows the file, side and line number.
   A single click leaves the diff alone. Type or paste your comment.
   Press **Enter** for a new line.
2. Press **Tab** to preview. **e** resumes editing and **Esc** cancels.
   Choose **y Start review** to save the first private comment on GitHub.
3. Double-click more lines and choose **y Add to review**. A gold ◆ marks lines
   with drafts. You can close Begira and reopen the same PR to continue.
4. Click **R Submit** or press **R** to read the pending comments together.
   Use **e** to add a summary and **Tab** to preview it. In the preview,
   **Tab** cycles through Comment, Approve and Request changes. Requesting
   changes needs a summary. Only Comment is available on your own PR.
5. Press **y** or click **y Submit** to publish the review. Esc keeps the
   pending comments private.

Begira rechecks the head, target branch and pending comments before each
write. Use GitHub to manage a review on an earlier commit, change or remove
a saved comment, or finish a review with more than 100 comments.
In the timeline, **R** still requests another review.

## Approve a PR

Press `a` from the reader or comments list, check the PR and commit, then
press `y` to approve. To include a review comment, press `e` before confirming,
write it in Neovim, save with `:wq` and review the preview. Esc cancels and
returns to the same selection. Begira verifies the PR is still open and
its head is unchanged, and submits the review for that commit. If a new
commit arrives, press Esc and `r` to review the update. Approval leaves
individual threads unchanged.

## Edit a PR

- Press `l` and type part of a label. Use ↑ / ↓ to select and Tab to complete.
  Press Enter to review the choice, then `y` to add it. Existing labels stay
  in place. Esc cancels.
- Press `e` to open a temporary Markdown file in a clean Neovim session.
  Vim or vi is used if Neovim is missing. Save and exit with `:wq` for a
  rendered preview. Press `e` to revise it, `y` to publish or Esc to discard.
  Begira rechecks the description before publishing. If someone changed it,
  the preview stays open and the update is blocked.

New mentions wait while a label or description edit is open, so the target PR
stays fixed. To practice without changing GitHub, run `begira demo`.

## Repository dashboard

Run `begira board owner/repo` for one live pane, or press `B` in a PR. To
open a grid of four repositories in a new Rex tab, copy the action from
[rex-board.lua](rex-board.lua) into `~/.config/rex/init.lua`, set the four
repository names and ensure `begira` is on the terminal's PATH. An absolute
binary path also works. Run `rex config check` and `rex config reload`, then
use `rex do prs` inside Rex or choose **Pull requests and deployments** from
the palette.

A pane of at least 60 columns and 24 rows shows the full dashboard.

- The header names the default branch with its CI status, head commit and
  the time since the last push.
- Each environment has a tile with the version it runs, the age of the
  newest deployment attempt, the PR that commit belongs to and a dot for
  each of the last ten attempts, oldest first. Click a tile for that
  environment's history.
- The tab bar switches between open PRs, yours, direct review requests,
  recent merges, deployment history and tags. Click a tab, press `1` to `6`,
  or move with the left and right arrows.
- **Latest merges** and **Latest tags** stay pinned below the open list.
  The tags heading counts the merges that are newer than the latest tag.

Smaller panes keep a dense layout: counts in the header, one line of
environments and a section title in place of the tabs. Every key still works.

Each PR lists your own open PRs first, followed by direct review requests
and the rest of the team. `◷ 5d` is the time since the PR was opened: green
within a day, gold after a week and red after a month. Use **q back** to
return from a PR to the board. **Latest merges** pins the three newest
merges. GitHub's merge time determines their order, so a new comment on an
older PR won't move it to the top. Environments show the newest GitHub
deployment attempt among the last 60 deployments. Each PR row uses the
deployment status of its exact head commit or, for a merged PR, its merge
commit. A release of a later commit doesn't prove that GitHub has a
deployment record for the PR itself.

**Tags** lists the 30 newest tags by commit date. Until you open it, the
board fetches only the three pinned tags. `◆` marks a tag with a
GitHub release and `◇` a bare tag. A row shows the release state, the PR
whose merge commit was tagged when Begira has it, the environments now
running that tag, the commit and the age of the release. Enter opens the
release on GitHub.

| Key | Action |
| --- | --- |
| `j` / `k`, arrows, Page Up / Page Down, `g` / `G` | Navigate |
| Left / right arrows, `h` / `l`, `1` to `6` | Switch tabs |
| Enter / `c` / `o` | Read the PR, open comments, or open GitHub |
| `T` | Open the selected PR’s timeline |
| `m` / `v` / `t` | My PRs, direct review requests, or all open PRs |
| Tab | Toggle the ten most recently merged PRs |
| `d` | Deployment history with environment, status, version, PR and UTC time |
| `e` in deployment history | Cycle through one environment at a time |
| Enter in deployment history | Read the PR that ends at the deployed commit |
| `R` | Tags and releases. Enter opens the selected one on GitHub |
| `/` | Search every repository you can open and switch the board to it |
| `r` / `?` / `q` | Refresh, help, or return from a view and close the pane |

The board counts unresolved and resolved inline threads. A `+` marks a
lower bound when a PR has over 100 threads. Press `c` for the paginated
review list. A green check means success, a red cross means failure, and a
dash means no status was reported. Each board refreshes every minute and
listens for local push notifications. The last successful list stays on
screen during a refresh.

A board paints the last responses it saved for that repository in
`~/.cache/begira/boards`, then refreshes. It loads in three GitHub requests.
PRs and the catalog of tags, releases and deployments arrive side by side.
Review decisions and per-commit deployments follow, because GitHub is slow
to compute them. Until they arrive, a PR row shows the latest review state.

`/` opens a search over every repository you own, collaborate on or can see
through an organization. Type part of a name: exact names rank first, then
prefixes, substrings, owner matches and letters in order. Archived
repositories rank last. Enter opens the selection, or a full `owner/repo`
that the list does not hold. The list is cached for six hours and refreshed
in the background. A board opened from a PR in a Rex pane returns to
the reader when a new PR is mentioned.

## Automatic Rex panes

On macOS, with Rex and `gh` on your path, run this from the repository root.
It builds the standalone binary into `~/.local/bin` and starts a per-user
LaunchAgent. Run the same command after upgrading.

```sh
./begira/install-macos.sh enable
```

For a foreground listener on macOS or Linux, start Rex and run `begira watch`
instead. A lock prevents multiple listeners for the same account. No changes
to Claude Code, Codex or Rex configuration are required.

Try pasting a GitHub PR URL into a Claude Code or Codex prompt in Rex.
A link in a reply works too, including a terminal hyperlink with a short
caption. Begira also understands `owner/repo#42`, `PR #42 in owner/repo`,
and, inside a checkout with a github.com origin, `PR 42`, `pull request #42`
and `#42`. It checks ambiguous issue numbers against the pulls endpoint before
opening a pane. For unqualified numbers like `PR #42`, the listener looks
for the matching link in that pane, then a repository flag such as
`gh pr view 42 -R owner/repo`, a `cd` or `git -C` checkout, and finally the
agent's working directory. It verifies the inferred PR with GitHub before
opening it. If that fails, a later repo hint can resolve the same number.
Use the full URL to disambiguate repositories that share a PR number.

The first mention splits the reporting pane on the right at 42% and leaves
focus in the conversation. Later mentions update that same reader. Each
source pane has its own history of up to 32 PRs. Closing the reader with
`q` lets the next mention create a new split.

When Begira has focus, the listener sets the active Rex tab label to the
current PR title (up to 128 characters). Moving focus away or closing the
pane restores the previous label. A manual rename while reviewing takes
precedence. This also works for a standalone Begira pane in Rex while
the listener is running.

### Immediate updates after agent pushes

To refresh readers when a Claude Code or Codex shell command pushes a
branch, install the optional agent hooks from the repository root. This
requires Python 3 for setup and the binary at `~/.local/bin/begira`.

```sh
./begira/install-agent-hooks.py enable
```

The installer backs up each changed file and adds an asynchronous
`PostToolUse` handler to Claude Code's `settings.json` and Codex's
`hooks.json`. Use `--agent claude` or `--agent codex` to configure just one.
Review and trust the new Begira hook in Codex with `/hooks`. Start a new
agent session if the current one hasn't picked up the change. Remove the
entries with `./begira/install-agent-hooks.py disable`.

The hook sends local refresh requests for `git push` and GitHub CLI PR
changes that report a PR URL. A push targets readers of the affected head
repository and branch, including forks. If Git omits the destination,
all live readers refresh. It leaves the selected PR and pane focus alone.
The one-minute refresh works independently of these hooks and Rex.

### What the listener sees

The embedded Lua script runs through `rex do --all` on the local server.
It uses Rex program status events and the foreground process ID to sample
the reporting Claude Code or Codex terminal during a turn. It samples again
when the agent finishes. The listener identifies submitted prompts and
replies by their visible markers and skips common tool rows and the draft
input. It uses the event's session and block IDs even when several Codex
panes share one background process.

Detection depends on the terminal UI. Collapsed pastes, text that scrolls
away between samples, custom prompt markers or disabled program status
reports can prevent detection. Run `begira <URL>` to open a PR directly.

Screen content is parsed in memory. The listener keeps a lock and local
Unix sockets in `~/.cache/begira`. Only GitHub PR links and refresh targets
(repository, branch or PR number) are sent to readers. The hook parses tool
data in memory. No prompts, transcripts or patches are written
to the wiki or to a Begira log.

### Manage the macOS listener

```sh
launchctl print "gui/$(id -u)/com.thinking-os.begira"
./begira/install-macos.sh disable
```

Disabling removes the LaunchAgent and leaves `begira` installed. The watcher
does not start the Rex server. If Rex is offline, launchd retries after a
short delay.

## Development

Run `make check-begira` from the repository root for formatting, Clippy,
offline tests and dependency checks. Run `cargo deny check` inside
`begira/` for the dependency policy. For a live smoke test, mention two
PRs in one Rex tab, verify focus stays in the source pane and switch
between them with the arrow keys. Try a second tab to check isolation.
