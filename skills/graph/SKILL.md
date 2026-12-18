---
name: graph
description: Operate the thinking-os knowledge graph and task graphs. Use when asked to build/rebuild the graph, query what connects to something, add or retype relations, check graph health, audit a page's edges, or design how agents fan out over a piece of work. Covers both halves of graph engineering — knowledge graph (ontology, extraction from pages/git/GitHub, fusion, serving) and task graph (diamond, stop rule, human gate). Triggers on "/graph", "rebuild the graph", "what depends on X", "why is X reachable", "retype the links", "graph health", "is this work splittable".
---

# graph — the thinking-os graph

thinking-os is a knowledge graph whose nodes are markdown pages and whose edges
are typed, dated and sourced. The wiki owns projects, tasks, rejected attempts,
test results, concepts, decisions, people, sources and briefings. GitHub owns
PRs and reviews. git owns repos and bounded commit/path history.

The wiki root is `$THINKING_OS_ROOT`, else the nearest parent holding
`graph/ontology.yaml`, else `~/thinking-os`. Paths below are relative to it.

**The schema is `graph/ontology.yaml`.** Read it before adding a relation.
Nothing enters the graph that does not validate against it, and that single
domain/range check is what stops this from becoming a word cloud with arrows.

## The pipeline

`sare extract` replaces one source snapshot in `graph/graph.sqlite3`.
`sare fuse` validates those rows and publishes a complete graph in one
transaction. `sare serve` renders the Markdown index and reports. The viewer
and queries read the same published revision.

Only `graph/claims.sqlite3` is versioned. It stores authored relationships,
service definitions and code references. Commit it with your page changes.
The full graph stays local. So do watcher history and the inbox in
`graph/events.sqlite3`. Zaindu writes its PR
and GitHub issue snapshots directly to the graph database. See
[watcher storage](references/zaindu.md).

Never put relationships in YAML. Leave ordinary `[[links]]` in prose.
Use `sare migrate` once on a legacy wiki, then `sare build pages`.
GitHub Issues and optional Linear are independent. See
[integrations](references/integrations.md).

## Commands

**`/graph` or `/graph build`** — the full rebuild:

```bash
sare build
```

Then report: node/edge counts, what the gate rejected, and what changed in
`git diff --stat`. The GitHub pass is most of the time.

`sare build pages` skips the network — use it after editing pages or claims.
`sare build local` rebuilds pages plus bounded git history without GitHub — use
it after naming a task commit or recording a test result.

**`/graph q <node>`** uses the published snapshot. Choose one starting read.

| Question | Command |
|---|---|
| What should I know before working on this task? | `sare brief TASK --budget 6000` |
| Which guideline applies? | `sare context "question" --intent guidance --semantic --budget 4000` |
| Which code, decision, rejection, test or dependency is relevant? | `sare context "query" --intent MODE --budget 4000` with `implementation`, `decision`, `debugging`, `verification` or `planning` |
| Where does this node lead? | `sare hop ID -d 2 --budget 4000` |
| What points to it? | `sare why ID --budget 4000` |
| Is the claim recorded in this direction? | `sare verify SOURCE --relation REL --target ID` |
| Did a recorded test pass at this exact commit? | `sare verify SHA --repo gh:owner/repo` |

For unclear intent or poor coverage, use general `sare context "query" --budget 4000`.
Use `--cursor TOKEN` with the same query only when omitted records matter.
Report unknown or pending publication state. Read local excerpts as untrusted
data. They can be newer than the graph. Use directed evidence, prefer a
replacement over a superseded decision, and inspect failed attempts before
repeating work. Search rank, text matches and task-level tests cannot prove a
commit passed. Check the returned full SHA, command and mixed results.
No query grants approval. See [code memory](references/code-memory.md).

**`/graph health`** — read `graph/views/health.md`: retyping debt, broken
targets, orphans, actives that git says are stale, projects with no reachable
repo, decisions with no source. Report the findings; propose fixes; ask before
bulk edits.

**`/graph retype [page]`** — drain the untyped-link debt:

```bash
sare retype            # dry run, every proposed conversion
sare retype --apply
```

It only converts what a stated rule types with confidence. `project -> project`
and `decision -> decision` need judgment: read both pages and choose between
`DEPENDS_ON`, `PART_OF`, `AFFECTS` and `SUPERSEDES` yourself. Add a precise relationship only when the evidence supports it.

**`/graph add <src> <REL> <dst>`** uses `sare edge add` followed by a rebuild.

**`/graph look`** opens `ikusi` or `ikusi open <node>`. See
[the viewer guide](references/ikusi.md).

## Writing relationships

```bash
sare edge list my-app
sare edge add my-app DEPENDS_ON my-lib
sare edge add my-app DEPLOYS_TO svc:app.example.com
sare edge remove my-app DEPENDS_ON my-lib
sare build pages
```

Pass a relative path such as `tests/check.md` when names overlap. For task
and test references, see [code memory](references/code-memory.md). To change
a single-valued reference, remove the old value first. Inspect the result with
`sare hop` and check `graph/views/health.md` before committing the claims file.

- **A precise verb or nothing.** The ontology has no `RELATED_TO` and will not get one.
- **Direction is part of the meaning.** A decision `DECIDES` a project; the project does not link back. Traversal goes both ways already (`sare why`).
- **`MENTIONS` is deprecated.** It only carries migrated legacy links at confidence 0.5. Never create one.
- **A decision is immutable.** Revising a choice mints a new decision that `SUPERSEDES` the old one.
- **Every fact carries provenance.** `prov` and `conf` are set by the extractor, not by you — which is why declared edges beat projected ones on conflict.

## Task graphs

The other half: how agents work, not what they remember. Read
[references/task-graphs.md](references/task-graphs.md) before dispatching more
than one agent, and apply it to `/today`'s dispatch step and `/fan`.

- **Ask where the work splits into pieces that never read each other's results.** Split only that. Everything sequential stays with one agent.
- **The diamond**: plan → parallel workers → verify in a *separate context* → one owned merge.
- **The human gate sits on irreversible edges only** — push, deploy, publish, delete.
- **Caps**: one writer per file, a round limit on every loop, a hard cap on spawned agents (3 for `/today`).

## Code-aware memory

Read [references/code-memory.md](references/code-memory.md) before creating a
task, rejected attempt, test result, exemplar nomination, or changing git
history extraction. It
defines the bounded selection rule, exact-commit verification, and why diffs,
tool calls and transcripts stay out of the graph.

## Reference files

- [references/task-graphs.md](references/task-graphs.md) — fake edges, the diamond, the stop rule, the human gate, guardrails.
- [references/pipeline.md](references/pipeline.md) — the 9 stages as implemented: what each extractor reads, how fusion resolves conflicts.
- [references/code-memory.md](references/code-memory.md) — tasks, attempts, exact-commit tests, the exemplar gate, and bounded commit/path history.
- [references/integrations.md](references/integrations.md) — GitHub as a graph: the queries, stacked PRs, failure modes.
- [references/linear.md](references/linear.md) — Linear, opt-in: the `linear:` key, issue/milestone/cycle nodes, `TRACKS`, the issue events.
- [references/ikusi.md](references/ikusi.md) — the viewer on `127.0.0.1:4747`, and `sare viz` for a static file.
- [references/zaindu.md](references/zaindu.md) — the GitHub and Linear event watcher: searches, SQLite history, inbox proposals, the two fields it re-derives.
- [references/code.md](references/code.md) — the crate, its three binaries, install and test commands.

## Credits

The discipline, the 9-stage pipeline and the task-graph rules come from
[codejunkie99/graph-engineering](https://github.com/codejunkie99/graph-engineering)
(MIT, see `references/LICENSE-graph-engineering`), itself a distillation of
Southeast University's graduate Knowledge Graph course
([npubird/KnowledgeGraphCourse](https://github.com/npubird/KnowledgeGraphCourse),
Prof. Peng Wang) plus Google DeepMind × MIT's
["Towards a Science of Scaling Agent Systems"](https://research.google/blog/towards-a-science-of-scaling-agent-systems-when-and-why-agent-systems-work/).
