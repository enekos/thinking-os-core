# thinking-os — operating schema

The owner's personal knowledge graph. Pages are markdown nodes, edges are
typed and sourced. The LLM writes; the owner reads and asks. This directory is
data only; the engine is the **thinking-os-core** repo.
This file loads into every session: keep it short, detail belongs in a skill.

## Layout

```
projects/ tasks/ attempts/ tests/ concepts/ decisions/ people/   pages
sources/  immutable ingested material     briefings/  past /today output
graph/    ontology.yaml (schema) · claims.sqlite3 (relationships, tracked) · views/ (generated)
log.md    append-only     index.md  generated     output/ reports/  gitignored scratch
```

## Rules

- **Never read `index.md` or `graph/views/work.md` whole.** Use `sare today`,
  `sare hop NODE -d 2`, `sare why NODE` or `grep`.
- Never edit `index.md` or `graph/views/`; they are generated.
- **Rebuilds are the owner's call.** Run `sare build`, `sare extract` or
  `sare today --refresh` only when asked for that run, even if a skill says to.
  If it is declined or blocked, stop. Mention pending changes if they matter.
- Relationships live in SQLite: `sare edge list|add|remove PAGE REL TARGET`.
  Commit `graph/claims.sqlite3` with the pages.
- Use a precise verb or none: if unsure, leave a `[[link]]` in the body. Never
  create `MENTIONS`. Decisions and sources are immutable; a revised decision is
  a new page that `SUPERSEDES` the old one.
- Before writing a task, attempt or test page, read the `graph` skill's
  `references/code-memory.md` and copy the folder's `_example.md`.
- File conclusions into pages. Delete raw dumps from `output/` when the report
  is done, anything with private data first.
- Trust git over the graph, and the graph over a page. Unknown → `status: unknown`.
- Terse pages: bullets, state over story. Do the bookkeeping silently.
- Commit small, only your own pages. Inbox: `zaindu proposals [--add TEXT | --done ID]`.

Page frontmatter: `title`, one-line `summary`, `type`, `updated: YYYY-MM-DD`;
projects add `status` (active | blocked | dormant | done | unknown) and `path`.

Log header: `## [2026-11-17] ingest | <title> → concepts/x.md, projects/y.md`

## Before coding, reviewing or designing

Open `concepts/library.md` and read the page it names for the task. New apps
start from `concepts/stack-defaults.md`; a deviation gets a decision page.
