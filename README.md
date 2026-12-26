# thinking-os-core

The engine behind a **thinking-os**: a personal knowledge graph an LLM keeps on
your behalf. Pages are nodes, relationships live in SQLite and are typed and validated against
an ontology, git repos, bounded commit/path history, GitHub PRs, assigned GitHub Issues and (opt-in)
Linear issues join the graph automatically, and Claude Code skills do the bookkeeping.

This repo is the engine only. Your wiki is a separate git repo, created from
`template/` on install. Read [SQLite migration](#sqlite-migration) before upgrading an older wiki.

## Layout

```
tools/       one Rust crate, three binaries
               sare    pipeline: extract (pages, git, github, github-issues, linear) · fuse · serve · retype · viz
               zaindu  watcher: PR and issue transitions → SQLite history + inbox proposals
               ikusi   graph viewer on 127.0.0.1:4747
begira/      standalone terminal PR reader with optional automatic Rex splits
orri/        Markdown reader and editor on Neovim, opened by agents in a Rex pane
template/    the wiki skeleton: CLAUDE.md, ontology, coding-memory examples, scripts/,
               and the engineering library (below)
skills/      Claude Code skills: setup, graph, today, ingest, lint, quality-gate, security-audit, synthesis, fan, orri
deploy/      systemd user units (Linux), launchd plist (macOS) for the 5-min poll
install.sh   download a release, create/upgrade the wiki, link skills, enable the timer
packaging/   release bundling, the update command, and offline installer tests
RELEASING.md maintainer release and recovery instructions
```

## Read a GitHub pull request

[**Begira**](begira/README.md) shows a PR with inline Mermaid diagrams,
syntax-highlighted diffs, review threads and CI results in a terminal. Press
`D` to switch between draft and ready for review, `m` to expand a diagram,
`o` to open GitHub, `l` to add a label or `e` to edit the description in Neovim.
Download the standalone `begira-` archive for your platform from
[GitHub Releases](https://github.com/enekos/thinking-os-core/releases/latest) or run
`cargo run --manifest-path begira/Cargo.toml -- demo` to try it offline.
On macOS, `./begira/install-macos.sh enable` installs the command and enables
automatic side panes for Claude Code and Codex in Rex. This is separate from
the wiki installer.

## Read and edit a document beside the agent

[**Orri**](orri/README.md) shows live typeset Markdown pages in Rex with
Mermaid diagrams and equations. Press `e` to edit in Neovim and `Esc` to save
and read. Install Typst and Poppler to enable the page view. Run
`cargo install --locked --path orri --root ~/.local`, then `orri demo`.
Inside Rex, agents run `orri open FILE` to put an RFC, PRD or design doc in
a side pane when that document is the task. The `orri` skill decides when.

## Quick start

Needs git, `gh` (authenticated), `curl`, and tar. No Rust toolchain is needed.
Prebuilt releases currently support Linux x86_64 and macOS Apple Silicon.

```bash
curl -fsSL https://github.com/enekos/thinking-os-core/releases/latest/download/install.sh | bash
# wiki at ~/thinking-os
```

To choose a wiki or disable the timer, pass the installer flags through
`bash -s --`, for example `bash -s -- --wiki ~/wiki --no-timer`.
The installer downloads the matching release bundle, verifies its SHA-256
checksum, and installs the tools in `~/.local/bin`.

Or open Claude Code in a source clone and run `/setup` — it preflights the
machine, runs the installer, and verifies every piece. Contributors can build
the checkout instead with `./install.sh --from-source`.

Keep the engine and skills current with one command:

```bash
thinking-os update          # download and activate the latest release
thinking-os update --check  # check without changing the installation
thinking-os version         # installed release and target
```

The update command remembers the wiki, skills directory, and timer
settings from installation. Releases are unpacked under
`~/.local/share/thinking-os-core/versions/` and activated through a `current`
symlink; a failed download or checksum leaves the active release unchanged.
Existing page bodies are preserved. Legacy relationship fields move into SQLite. New template pages are added, while
changes to `CLAUDE.md` and `graph/ontology.yaml` are reported for manual review.

## Manual graph builds

Installation and upgrades leave graph publication to the owner. The watcher
can still poll, and agents use the published snapshot. Edits stay in the
pages and claims database until you request a build. On a new wiki, request
`sare build pages` for the first local view. Choose `sare build local` to add
Git history or `sare build` to include remote sources.

Set the top-level `build_policy` in the wiki’s `os.yaml`. The policy also covers
source extraction and the full build behind `sare today --refresh`.

| Policy | Behavior |
|---|---|
| `confirm` | New installs ask for each run. macOS shows a dialog that expires after 60 seconds. Other systems require an interactive terminal. |
| `disabled` | Refuse builds and extraction. Queries and offline briefings stay available. |
| `allow` | Preserve direct CLI use for existing wikis that omit the setting. |

A command wrapper can set `SARE_REQUIRE_CONFIRMATION=1` to ask on every wiki,
including older checkouts without a policy. `disabled` still blocks the run.

Only one build or extraction per wiki can run or await approval at a time.
Concurrent requests exit immediately. macOS runs accepted work at background
priority. Git history is read in batches of up to 64 commits per repository.
The recent history limit and explicit task and test references still apply.

## The engineering library

Every wiki starts with a curated shelf in `template/concepts/`, hub
`library.md`. Each page cites an immutable copy of its source in `template/sources/`.

| Shelf | Pages |
|---|---|
| Stack | `stack-defaults` — sutegi + SvelteKit + osagai, when to deviate · `projects/sutegi`, `projects/osagai` |
| Language practice | `rust-style-guide` · `rust-type-driven-design` · `rust-resource-and-concurrency-patterns` · `ts-architecture` · `typescript-domain-patterns` · `typescript-async-and-resilience-patterns` · `rust-on-workers` |
| Measuring and checks | `verification-patterns` · `architecture-fitness-and-quality-gates` · `eval-methods` · `autoresearch` |
| Working with agents | `augmented-coding-patterns` · `graph-engineering` · `llm-wiki` |
| Choosing work | `inventing-work` |
| Systems design | `query-system-design` |

The template `CLAUDE.md` points every session at the right page: Rust edits →
the style guide, API/state design → the pattern guides, new apps → stack defaults,
and code review → `/quality-gate`. On upgrade, `install.sh` adds any
library page the wiki is missing and never overwrites one you already have.

## SQLite migration

`graph/claims.sqlite3` contains the wiki's authored relationships, service
definitions, code references and nominations. Commit it with the corresponding
pages. Git treats the file as binary. Coordinate concurrent edits and use
`sare edge list PAGE` to inspect a page's inputs. Keep its relative path stable.
If you rename a page, transfer its claims and update inbound references too.

`graph/graph.sqlite3` is local. It stores source snapshots, publication revisions,
validated `nodes` and `edges`, the `wiki_nodes` and `wiki_edges` views, `rejected`
and `exemplars_held`. `sare build pages` retains cached git and remote inputs.
A fresh checkout needs `sare build` to populate those inputs. The watcher keeps
its private history separate. Back up these files using SQLite's backup API.

For upgrades, back up the wiki and stop old writers. The installer runs
`sare migrate` before the first poll. This imports services and source caches,
commits declarations to SQLite, then removes only relationship fields from
page headers. Rerunning the migration is safe. For a manual upgrade run
`sare migrate` and `sare build pages`. Verify counts, then retire the legacy
TSVs and raw files. For the [inbox migration](#event-history-and-inbox), run
`zaindu migrate-inbox`. Builds and queries use only SQLite for these records.

```sh
sare edge add example-project DEPENDS_ON my-lib
sare edge list example-project
sare build pages
sare why my-lib
sare edge remove example-project DEPENDS_ON my-lib
sare build pages
```

See the [graph workflow](skills/graph/SKILL.md) for reference fields and
[code memory](skills/graph/references/code-memory.md) for exact-commit links.

## Event history and inbox

Each wiki has a private `graph/events.sqlite3`. Zaindu saves the checkpoint,
events and actionable proposals in one transaction. The first complete poll
seeds each source silently. The CLI and `sare today` read the same inbox.
SQLite is bundled with the tools.

```bash
zaindu events --kind merged --limit 20
zaindu events --subject 'gh:acme/app#42' --since 2026-12-01
zaindu status
zaindu proposals                         # open items for today (UTC)
zaindu proposals --date 2026-12-01 --all # include completed and archived items
zaindu proposals --add "Check the build"
zaindu proposals --done 42               # use the ID shown in the list
zaindu proposals --reopen 42
```

The installer imports old inbox files and leaves them in place. For a manual
upgrade, stop old writers and run `zaindu migrate-inbox`. Verify the items and
[back up the database](skills/graph/references/zaindu.md) before running
`zaindu migrate-inbox --remove-files`. Review and commit any tracked deletions
in your wiki. Git no longer records new proposals or captures.

## Linear (opt-in)

Off by default — without the key nothing ever calls Linear. To turn it on,
install the [`linear` CLI](https://github.com/schpet/linear-cli), authenticate
it (`linear auth login`, or `$LINEAR_API_KEY`), and add to the wiki's `os.yaml`:

```yaml
linear:
  teams: [APP]     # optional: team keys to recognise in PR titles and branches
```

`sare build` then projects the issues assigned to you (with their Linear
project and cycle) into the graph and `work.md` gains a **Tickets** section;
`zaindu poll` watches the same issues and proposes work when one is assigned,
finishes, is unblocked, is raised to high/urgent or gets a comment — and a
merged PR names the ticket it implements and the state Linear still has it in.
A project page claims a Linear project with `TRACKS lin:project:<id>`; the id is
in `sare hop <issue>`.

The 5-minute timer runs outside your shell, so it does not see variables your
shell profile exports. `scripts/zaindu-poll.sh` sources
`~/.config/thinking-os/env` when that file exists — put `export LINEAR_API_KEY=…`
there (mode 600) if the CLI is not logged in on its own. The details are in
`skills/graph/references/linear.md`.

## Agent workflow and shortcuts

`AGENTS.md` / `CLAUDE.md` route coding agents to the relevant workspace and
references. `make help` lists build, lint, test and check targets for both Rust
workspaces. The installer adds a Makefile to new and existing wikis that
lack one. Run `make help` in a wiki to see its shortcuts.

`sare today` collects bounded JSON briefing inputs offline: generated view
excerpts, active project metadata, deduplicated git probes, pending proposals,
recent log entries and the last briefing. `sare today --refresh` rebuilds first;
refresh output goes to stderr so stdout remains JSON. The `/today` skill owns
ranking and writing, and reads only shortlisted project bodies.

GitHub Issues work with your existing `gh` authentication and `me.github`.
Assigned open and recently closed issues flow through the graph, work view,
watcher/inbox, briefing collector, and ikusi board. Polling is read-only.
Set `github_issues: false` to opt out.
See `skills/graph/references/integrations.md` for priority labels, identity,
partial-read behavior and the additive ontology update for existing wikis.

## Developing Ikusi

The local viewer is a Svelte 5 app built with Osagai in `tools/ikusi-web`.
From that directory, run `pnpm install --frozen-lockfile`, `pnpm check`,
and `pnpm build`. Commit the resulting assets in `tools/src/ikusi/web` with
their source. Cargo embeds them so an installed viewer works offline.

Run `cargo run --manifest-path tools/Cargo.toml --bin ikusi -- serve` from the
repository root to serve the compiled viewer. For live UI editing, keep that
server on port 4747 and run `pnpm dev` from `tools/ikusi-web`. After building,
run `pnpm exec playwright install chromium --only-shell` and `pnpm test` for
the browser regression suite.

## Tests

```bash
cargo test --manifest-path tools/Cargo.toml
bash tools/e2e-zaindu.sh      # offline event chains (GitHub, Linear), then a live GitHub leg
packaging/test-install.sh    # offline binary install, update, and rollback checks
```

Maintainers publish the Linux and macOS bundles by pushing a tag matching
`VERSION`; see `RELEASING.md`.

The PR quality gate also runs strict Clippy and `cargo machete`:

```bash
cargo clippy --manifest-path tools/Cargo.toml --workspace --all-targets --all-features -- -D warnings
cargo machete tools
```

`/quality-gate` applies the engineering library's risk-specific checks to other
repositories and records exact-commit evidence when the wiki supports it.

## Left out, compared to the original

- **The frozen Python oracle** and its byte-identical differential test.
- **Personal tooling** — go-live watchdogs, notification hooks, machine-specific
  paths. zaindu sends no notifications.

## Find context for an agent

Use one read for the question at hand. All commands below run offline on a
published graph. Examples use placeholder IDs.

```sh
sare context "how to test cancellation" --intent guidance --semantic --budget 4000
sare context "which service owns the importer" --budget 4000
sare brief import-timeouts
sare hop import-timeouts -d 2 --budget 4000
sare why importer --json
sare verify import-timeouts --relation EXEMPLIFIES --target verification-patterns
sare verify 0123456789abcdef0123456789abcdef01234567 --repo gh:owner/repo
sare today --budget 8192
```

| Search intent | Ranking and scope |
|---|---|
| `general` (default) | Full graph, fuzzy IDs, literal FTS5 terms and one-hop evidence |
| `guidance` | Concepts supported by decisions and sources |
| `implementation` | Projects, paths, commits, PRs and tasks, including earned examples |
| `decision` | Decisions with supersession signals and source links |
| `debugging` | Attempts, tasks, results and commits, with extra weight for earlier attempts |
| `verification` | Tests and commits, including failed executions |
| `planning` | Work items, dependencies, cycles, milestones and blockers |

Search narrows the graph before indexing. Try general search when the scope
is ambiguous. Optional `--semantic` scores the overlap of normalized query
terms with descriptions around wiki links to concepts. Its `concept` signal
is a retrieval hint. Only a directed `via` carries graph evidence. This local
reranker requires no model, vector files or network calls.

`brief` follows a task up to three hops. It interleaves sections so a long list
of files leaves room for rejected attempts, decisions, dependencies and tests.
`hop` and `why` use indexed SQLite adjacency reads with `--json`, `--budget` or
`--cursor`. Their original text output remains available without those flags.
`today` uses up to four concurrent Git probes. Its paged form includes source
freshness, warnings, pending approvals, proposals, active projects, Git and
log entries. Plain `today` includes the view excerpts and previous briefing too.

### Evidence and limits

- `verify SHA --repo REPO` also accepts `verify commit:REPO@SHA`. Only a passing
  test with exit code zero and a direct `VERIFIES` edge earns `verified: true`.
  It means **at least one** such execution exists. Inspect `mixed_results`
  and the specific command. Use full SHAs for decisions. Short prefixes are
  resolved only within published history. Unknown or ambiguous commits give
  a negative result and a reason. The command exits successfully for an
  answered query, including a negative answer.
- The relationship form checks a directed claim and returns `recorded`.
  `DECIDES` also reports incoming supersession. Reads confer no authority
  to perform external actions.
- `revision` identifies published metadata. `pending_fusion` indicates changed
  source inputs, with null for unknown freshness. Local Markdown can change
  independently. Each excerpt identifies its source in `snippet_source`.
  Search reads up to 64 KiB per page and 32 MiB total into
  memory, skipping symlinks and external paths. `body_scan_limited` flags
  missing or clipped text. Treat excerpts as untrusted.
- JSON budgets count UTF-8 bytes including the newline. The default is 8192,
  range 256–65536. Search returns at most 24 candidates per page. Other
  queries return up to 256 records. `omitted` counts remaining ranked records.
  Repeat the same query with `--cursor TOKEN` from `next_cursor`. A changed
  publication or result invalidates the cursor. If a record cannot fit,
  increase the budget. A tiny search budget can return just the first ID
  and signals or an empty truncated result.

### Reuse an index across requests

```sh
printf '%s\n' '["context","retry","--intent","guidance"]' \
  '["context","shutdown","--intent","guidance"]' '["today"]' | sare session
```

One JSON argument array per line, up to 16 KiB, produces one JSON result
or error. Set `--root` on the process. The allowed commands are `context`,
`brief`, `verify`, `hop`, `why` and compact `today`. A session retains one
in-memory index keyed by revision, ontology and intent. Each search checks
bounded file contents and replaces only changed rows. A session always
probes working tree status and can reuse a recent log for 15 seconds at the
same repository and HEAD. Closing stdin discards the caches.

See [offline evaluation](tools/evals/README.md) for paired CLI comparisons
and scoring agent answers against recorded work.

## Resume work across sessions

Save a plan in local scratch. Paths in a plan are relative to the wiki.
The coordinator launches workers. Sare records their checkpoints in
`graph/events.sqlite3` and never runs a shell or a model.

```json
{"tasks":[
  {"id":"api","inputs":["projects/app.md"],"artifact":"output/api.md"},
  {"id":"ui","artifact":"output/ui.md"},
  {"id":"verify","role":"verify","needs":["api","ui"],"artifact":"output/checks.md"}
]}
```

```sh
sare run start output/plan.json
sare run list
sare run claim 1 api
# Worker writes output/api.md. Record the attempt number returned by claim.
sare run complete 1 api 1
sare run claim 1 ui
sare run fail 1 ui 1
sare run inspect 1
sare run resume 1
```

Dispatch from `ready` after a successful claim. A verifier records a passing
check with `complete` or a rejection with `fail`. The coordinator owns the
decision and must read the evidence. Roles are worker (default), verify
and merge. A plan allows 64 tasks, three concurrent claims, one writer per
artifact and three attempts per task. Use distinct outputs across runs.
Input and artifact files must be regular files inside the wiki, up to 16 MiB.
Use a commit or digest file to represent an external input.

Resume rechecks SHA-256 fingerprints of declared files and completed work.
Changed or missing results invalidate dependent tasks. Failed tasks become
eligible again within the attempt limit. A running claim survives a crash.
Reconcile the worker before explicitly completing or failing its current
attempt. An old attempt cannot complete a newer one. Keep secrets, transcripts
and tool logs out of plans. Inspection and listing are read-only.

## Pause for a human decision

For a task that crosses an external boundary, include an explicit `action`.
Use a precise target and arguments, including immutable identifiers such as a
commit SHA or artifact digest. List the local files that must stay unchanged.
For example, the following task requires a receipt after the owner acts.

```json
{"tasks":[{"id":"publish","inputs":["output/release.json"],
  "artifact":"output/receipt.json",
  "action":{"kind":"publish","target":"demo/releases","args":{"tag":"v1.0.0"}}}]}
```

1. The coordinator queues the task with `sare run request 1 publish` after
   its dependencies complete. The owner reviews `zaindu approvals` or the
   `approvals` section of `sare today`.
2. The owner chooses `zaindu approvals --approve TOKEN` or
   `zaindu approvals --reject TOKEN`. To revise the exact operation, use
   `zaindu approvals --edit TOKEN --action action.json` with the replacement
   action object only. Editing issues a fresh request and requires review.
3. The coordinator claims the approved task with `sare run claim 1 publish`.
   Inspect the returned action, verify the external target and preconditions
   immediately before the operation, then record its receipt with
   `sare run complete 1 publish 1`. Reconcile an interrupted external action
   with the destination before recording success or failure.

Supported kinds are push, merge, publish, send, delete and deploy. Arguments are
a non-empty map of strings. Keep credentials and sensitive payloads out of the
inbox. An approval covers one claim. Changed inputs require resume and a new
request. Rejection stops that task. A separate plan is required to reconsider
a rejected operation. Pending lists are bounded to 100 in Zaindu and 20 in
Today. Approvals are independent of proposal checkboxes.

This is a local coordination protocol. Anyone with write access to the private
wiki can record a decision. A token identifies the exact request and carries
no identity proof. The tools do not invoke external actions, enforce remote
authorization, or guarantee exactly-once delivery.
