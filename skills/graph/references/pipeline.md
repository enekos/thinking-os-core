# The 9 stages, as implemented here

The discipline's pipeline, mapped onto the code that runs it. Model the domain
**before** extracting; fuse **before** storing; verify at every stage.

| Stage | Where it lives | Notes |
|---|---|---|
| 1 scope & value test | settled — see below | multi-hop queries, recurring entities |
| 2 representation | typed edges in SQLite | indexed property graph |
| 3 ontology | `graph/ontology.yaml` | node types + relations, domain and range |
| 4 entities | `sare extract pages/git/github/linear` | nodes, one extractor per owner |
| 5 relations | same pass | edges, constrained to the ontology's list |
| 6 events | `zaindu` → `graph/events.sqlite3` | GitHub and Linear transitions, indexed history and local proposals |
| 7 quality gate | `sare fuse` | domain/range, cardinality, danglers → `rejected` |
| 8 fusion | `sare fuse` | alias map, conflict policy, node-attribute merge |
| 9 serve | `sare serve` | 4 markdown views + `hop`/`why` for agents |

## 1 — why a graph earns its keep

A graph pays off when queries are multi-hop, when entities recur across
documents, or when the relationships *are* the data:

- *"which of my projects has a PR waiting on a red check"* is
  project → repo → PR → checks — three tools, or one traversal.
- A shared library recurs across many project pages. Each said so in prose;
  as an edge it is one query.
- The value of a project catalog is which project blocks which. That is an
  edge set, not paragraphs.

A graph does **not** pay off for `briefings/` or `sources/` — append-only logs
read by date. They are nodes with almost no edges, and that is correct.

## 2 — representation

Authored inputs live in the versioned `graph/claims.sqlite3`. Each claim
belongs to a relative page path. `sare edge list PAGE` shows the input fields.
Use `sare edge add` and `sare edge remove` to maintain them. The `services`
table holds manually maintained `id`, `title` and `summary` columns.

`graph/graph.sqlite3` contains source snapshots and validated graph tables.
A source replacement is atomic. Fusion publishes nodes, edges, rejections
and a new revision together. Readers see a consistent revision.

```bash
sqlite3 -readonly graph/graph.sqlite3 "SELECT src,dst FROM edges WHERE rel='DEPENDS_ON'"
sqlite3 -readonly graph/graph.sqlite3 "SELECT src,rel,dst,reason FROM rejected"
```

Time and provenance attach to every edge as columns: `since`, `prov`, `conf`,
`evidence`. Decided at stage 2 on purpose — retrofitting provenance after
extraction is how graphs become untrustworthy.

## 3 — ontology

Two rules, both enforced:

- **Every relation gets a precise verb.** The one vague relation, `MENTIONS`,
  is `deprecated: true`, carried at confidence 0.5, and counted as debt in
  `health.md`.
- **If two types are confused, keep them apart.** One wiki `project` type;
  GitHub repos are `repo`, never a second kind of project.

`DECIDES` vs `AFFECTS` exists for the same reason: one decision settles one
subject and constrains several others. One relation for both would make every
decision look like it settled five projects.

## 4-6 — extraction

Five extractors, one per source of truth (`linear` only runs when `os.yaml` has a `linear:` key). Each writes `sources`, `raw_nodes` and `raw_edges`. Fusion owns validation.

| Extractor | Reads | Emits |
|---|---|---|
| `pages` | page metadata and SQLite claims | every wiki node; declared edges at conf 1.0; legacy links as MENTIONS at 0.5 |
| `git` | `path:` and `history:` on projects; task `commits`; test `commit` | repos and `LIVES_IN`; bounded timestamped commits and changed paths; `CONTAINS`, `TOUCHES`, declared `IMPLEMENTS`, `TESTS`, `VERIFIES` |
| `github` | `gh search prs` then `gh pr list --json` per repo | PR nodes with check status; `OPENED_IN`, `AUTHORED_BY`, `REVIEWS`, `DEPENDS_ON` for stacks |
| `github-issues` | `gh api graphql`: assigned open/recently closed GitHub Issues | issue/repo/person nodes; `OPENED_IN`, `ASSIGNED_TO`, `BLOCKS`, `SUBTASK_OF`, `IMPLEMENTS`; keeps last complete pull on failure |
| `linear` | `linear api`: issues assigned to me, open or finished in the last 30 days | issue, milestone (a Linear project) and cycle nodes; `SCOPED_TO`, `PLANNED_IN`, `ASSIGNED_TO`, `SUBTASK_OF`, `BLOCKS`, and `IMPLEMENTS` from each attached PR |

Plus the `watch` snapshot, written by `zaindu poll` — the only source that
still sees a PR after it merges.

Git history is selective: 20 recent non-merge commits per project by default,
plus older commits explicitly named by tasks and test results. Commit bodies,
diffs, file contents, tool calls and transcripts are never extracted. See
[code-memory.md](code-memory.md).

GitHub PR lists refresh per repository. An empty complete list retires that
repository’s PRs. Failed, malformed or oversized lists (over 500 open PRs)
retain cached rows. Incomplete discovery keeps unseen repositories too.
`sare today` reports `github_scopes` with last success and warnings. Run
`sare extract github --retry` to rediscover repositories and retry failed or
new ones, then `sare fuse` and `sare serve`. The top-level GitHub timestamp
records the last complete sweep. Other remote sources retain their last
complete snapshot on failure.

No stage calls an LLM: structured sources (`gh --json`, `git`, YAML
frontmatter) need no model. An LLM would only be needed to extract from prose.

## 7 — the quality gate

`sare fuse` rejects, in order: unknown relation, dangling endpoint, domain
violation, range violation, self-edge, then many-to-one cardinality (keeping the
highest-confidence edge). Every rejection goes to the `rejected` table
**with its reason** and surfaces in `health.md`.

Rejections are never silently dropped. A growing pile means an extractor or the
ontology is wrong — or that pages carry genuinely broken `[[links]]`.

## 8 — fusion

- **Aliases** in `ontology.yaml` → `fusion.aliases` fuse the same real-world
  thing across surface forms: a GitHub login and a wiki person slug are one node.
- **Node attributes** merge non-destructively: a value a page declares beats a
  projected blank; a projected value fills a blank the page left.
- **PR observations** keep lifecycle, checks and failure details together. A merge
  is terminal. Otherwise the latest GitHub update wins, with observation time
  breaking ties. An empty failure list clears earlier failures.
- **Edge conflicts** resolve by `higher-conf-then-newer`; the loser's provenance
  is appended to the winner's `evidence`, so both are recorded.
- Git preserves `graph/claims.sqlite3`. Re-extraction rebuilds mirrored rows.

## 9 — serving

- `index.md`, `graph/views/{work,projects,health}.md` — regenerated, never edited.
  `work.md` is PR-centric: your open PRs, review requests waiting on you, red
  checks named. "You" is `me.github` in `os.yaml`.
- `sare hop <node> -d N` — a bounded subgraph with provenance on every edge.
  Reach for it instead of grepping: it fits in context and says *how* two
  things connect, not just that they co-occur.
- `sare why <node>` — inbound edges. "How is this reachable", and names orphans.

## What is deliberately missing

- **Wiki edit events.** zaindu watches PRs and issues. `log.md` and
  `briefings/` hold the rest as prose.
- **Embeddings and link prediction.** At this size, `grep` and a 2-hop
  traversal beat anything a model would infer.
- **LLM extraction from prose.** Dependencies stated in sentences become typed
  edges by hand. If that backlog grows past a few hundred, stage 4-6 gets an
  LLM pass — ontology in the prompt, span provenance on every triple, a 50-item
  hand check before anything is trusted. Not before.

## Incremental builds

Page projections are keyed by file contents, relative path, claims and ontology.
Extraction updates freshness even when a source has the same content. A build
reuses a publication when source versions, PR precedence, services and ontology
match. Explicit `sare fuse` forces publication. Serving checks the output digest
and revision plus the owner for work and UTC day for health and projects.
`sare today` exposes pending fusion and stale briefing views under `publication`.
Cache tables are local and created on the first write to an older graph.
