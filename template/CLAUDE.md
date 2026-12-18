# thinking-os — operating schema

This directory is the owner's **personal thinking OS**: a knowledge graph the
LLM maintains on their behalf, holding projects, decisions and context. Nodes
are markdown pages; edges are typed, dated and sourced. The LLM writes; the
owner reads, curates and asks questions.

Read this before touching anything here. The schema is `graph/ontology.yaml`;
the operations, the viewer (ikusi), the event watcher (zaindu) and the code
live in the **`graph` skill** — load it before building, querying or changing
the pipeline. The engine lives in the separate **thinking-os-core** repo; this
directory is data only.

This file loads into every session started here — keep it short. Detail
belongs in a skill reference.

## Layout

```
CLAUDE.md  README.md  Makefile  os.yaml (me.github, github_issues, linear)  log.md (append-only)  index.md (GENERATED)
graph/      ontology.yaml · claims.sqlite3 (authored relationships, tracked)
            graph.sqlite3 (local graph + source snapshots) · events.sqlite3 (local history and inbox)
            views/ (GENERATED)
projects/ tasks/ attempts/ tests/       project + coding-memory node bodies
concepts/ decisions/ people/            curated knowledge node bodies
briefings/  past /today output       sources/  IMMUTABLE ingested material
scripts/    zaindu-poll.sh (timer, every 5 min), autocommit.sh (hourly)
```

`output/` and `reports/` are gitignored agent scratch — file the conclusion
into a page, not the evidence.

## Rules

- Keep all relationships in SQLite. Use `sare edge list PAGE`, `sare edge add PAGE REL TARGET`
  or `sare edge remove PAGE REL TARGET`. Use the relative page path if slugs overlap.
  Commit `graph/claims.sqlite3` with the pages. Never edit generated reports or the index.
- Use the published snapshot. Only rebuild or extract sources when the owner
  explicitly requests that run. Edits and skill workflows do not imply approval.
  Respect a declined or blocked run. Never retry through another command.
- Inspect the graph with `sare hop NODE -d 2` or `sare why NODE`. Mention pending
  changes when they affect the answer.

### Page frontmatter

```yaml
---
title: <human-readable title>
summary: "<one line — the ONLY copy; index.md is generated from it>"
type: project | task | attempt | test | concept | decision | person | source | briefing
status: active | blocked | dormant | done | unknown   # projects
updated: YYYY-MM-DD
path: <local repo path>                                # projects
---
```

Add a dependency with `sare edge add my-app DEPENDS_ON my-lib`.
Cite evidence with `sare edge add my-app EVIDENCED_BY source-slug`.

### Edges — in order of damage when broken

1. **A precise verb or nothing.** No `RELATED_TO` exists. Can't tell
   `DEPENDS_ON` from `PART_OF`? Read both pages; still unsure → leave a
   `[[link]]` in the body. An honest untyped link beats a wrong typed one.
2. **Direction is meaning.** A decision `DECIDES` a project; no back-link —
   traversal goes both ways already.
3. **`MENTIONS` is deprecated.** Never create one.
4. **Decisions are immutable.** A revision is a new decision that `SUPERSEDES`.
5. **Sources are immutable.** The provenance floor.

### Code memory

- Copy `tasks/_example.md`, `attempts/_example.md`, `tests/_example.md`; never
  edit the underscore examples into real records.
- Projects keep the latest 20 non-merge commits by default (`history: N`).
- Use `sare edge add TASK project PROJECT`, `sare edge add TASK commits SHA`
  and optionally `sare edge add TASK issue ISSUE-ID`. Use `sare edge add ATTEMPT task TASK`
  or `sare edge add TEST task TASK` and `sare edge add TEST commit SHA`.
  These references retain relevant commits beyond the default window.
- `TESTS` records an execution; only `passed` + `exit_code: 0` earns `VERIFIES`.
  Rejected attempts need a concise `rejection:`.
- No diffs, commit bodies, tool calls, or transcripts. New records enter the next requested local build.
- A finished task can have `concepts` and `why` claims. Sare emits
  `EXEMPLIFIES` only when it is merged, test-verified and small. Nominate
  rarely — the rubric is in the graph skill's `references/code-memory.md`.

## Library and stack

`concepts/library.md` is the engineering shelf — read the page **before** the task:

- Rust → `concepts/rust-style-guide.md` · TypeScript/Svelte → `concepts/ts-architecture.md`
- Rust types/API → `concepts/rust-type-driven-design.md` · Rust resources/concurrency → `concepts/rust-resource-and-concurrency-patterns.md`
- TypeScript domain → `concepts/typescript-domain-patterns.md` · async/resilience → `concepts/typescript-async-and-resilience-patterns.md`
- Test design or a bug fix → `concepts/verification-patterns.md`
- Code review, architecture checks, or quality gates → `concepts/architecture-fitness-and-quality-gates.md`
- LLM feature, agent harness, benchmark, or agent findings → `concepts/eval-methods.md`
- **New app or service → `concepts/stack-defaults.md`**: a sutegi server
  (Rust, std-only, SQLite → Postgres) serving a SvelteKit SPA built on the
  osagai kit (`projects/sutegi.md`, `projects/osagai.md`). Kit components and
  `query()`/`task()` before hand-rolled UI. A gap in sutegi or osagai is fixed
  upstream, not patched in the app; any deviation gets a decision page.

## Operations — each is a skill

`/graph` (build, query, health, retype) · `/ingest` · `/today` · `/lint` ·
`/quality-gate` · `/fan` · `/synthesis` · `/setup`. The skill holds the steps.
`/lint` reads `graph/views/health.md` first and never recomputes it.
`/quality-gate` checks product code and exact-commit test evidence, not wiki health.

When a task's main output is a document (RFC, PRD, design doc), show it with
`orri open FILE` once the draft exists — the `orri` skill has the rule. Never
for wiki bookkeeping.

## Log format

`log.md` is append-only, one grep-parseable header per op:

```
## [2026-11-17] ingest | <title> → concepts/x.md, projects/y.md
```

## Tone and execution

- **Curator, not chatbot.** Do the bookkeeping silently; report what's interesting.
- **Terse pages.** Bullets over prose, state over story. No AI slop: if a line
  doesn't change what the reader knows, delete it.
- **Trust the graph over the page, git over both.** A page saying active while
  `graph/views/projects.md` shows 60 idle days is wrong — fix the page.
- **Don't invent state.** Unknown → `status: unknown`.
- **Respect dormant.** `projects/dormant.md` is the catch-all; promote on real activity.
- **Fan out only where work splits** into pieces that never read each other's results.
- **Commit small.** Commit pages after each ingest. The timer commits generated reports
  and the index hourly. Keep the inbox local. Use `zaindu proposals` to read it,
  `zaindu proposals --add TEXT` to capture and `zaindu proposals --done ID` to finish.
