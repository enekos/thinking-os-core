# thinking-os

A personal knowledge graph kept by an LLM. You decide when to rebuild. The LLM
files and links notes using the existing snapshot.

- **Pages are nodes** — `projects/`, `tasks/`, `attempts/`, `tests/`,
  `concepts/`, `decisions/`, `people/`, `sources/`, `briefings/`. Markdown with
  YAML frontmatter.
- **Edges are typed** — maintained in `graph/claims.sqlite3` and validated against
  `graph/ontology.yaml`. Git repos, bounded commit/path history and GitHub PRs/assigned Issues
  join the graph automatically.
- **Views are generated** — `index.md`, `graph/views/{work,projects,health}.md`.
  Edit the source pages. Generated views change on the next requested build.

Use `sare edge list PAGE` to inspect authored relationships. Add or remove one
with `sare edge add PAGE REL TARGET` or `sare edge remove PAGE REL TARGET`.
Commit `graph/claims.sqlite3` alongside your page changes. Verify edits with
`sare edge list PAGE`. Rebuilds require an explicit owner request. Choose
`sare build pages` for pages, `sare build local` to include Git history or
`sare build` to include remote sources. In `os.yaml`, `build_policy: confirm`
asks before each run. A declined request leaves the previous snapshot in place.

## Daily use (in Claude Code, from this directory)

| Command | Does |
|---|---|
| `/today` | ranked briefing from your PRs, projects and git |
| `/ingest <url\|paste\|file>` | file new material onto the right pages |
| `/graph` | query the current snapshot and read its health report |
| `/lint` | contradictions and drift the graph can't see |
| `/quality-gate` | risk-led code review, tests, and exact-commit evidence |
| `/synthesis` | compact the log and project pages |
| `/fan <work>` | split work across agents — only where it splits |

`make status` shows the watcher's state
and `make events` lists its 20 most recent events. `make today` collects briefing
inputs offline. `make today-refresh` rebuilds first. See `make help` for all shortcuts.

GitHub Issues use the existing `gh` login and `me.github` in `os.yaml`.
Optional Linear remains independent. Both feed the work view and event inbox.

Look at the graph: `ikusi` (opens `http://127.0.0.1:4747`).

For coding work, copy the underscore examples in `tasks/`, `attempts/`, and
`tests/`. Tasks name implementing commit SHAs; attempts preserve rejected
approaches and why; test pages record exact commands and exit codes.
The next requested local build indexes these records offline.
No diffs or agent transcripts are indexed.

Every five minutes zaindu records PR and issue transitions in
`graph/events.sqlite3`. Run `zaindu events --subject 'gh:acme/app#42'`
for one timeline. Back up this database separately from Git.

Run `zaindu proposals` for today's open items in the same database. Use
`zaindu proposals --add "Call the team"` for a capture, `--done ID` to finish
an item and `--reopen ID` to bring it back. Use `--date YYYY-MM-DD --all`
to include completed and archived items for a UTC date. These changes stay
local and leave pages and remote issues alone.

Engine, install and upgrades: the **thinking-os-core** repo (`/setup`).
