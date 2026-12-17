---
title: Faster candidate search
status: draft
updated: 2026-12-17
---

# RFC: Faster candidate search

> [!NOTE]
> This is the bundled sample. Press `i` to edit, `g?` for the keys and `q` to close.

Search takes **1.8 s at p95**. Recruiters *abandon* a query after about a
second, so the goal is `p95 < 400 ms` without changing ranking. See the
[current design](https://example.com/search-design) and [Rollout](#rollout).

## Options

| Option | p95 | Cost | Risk |
| :-- | --: | --: | :-: |
| Add a covering index | 900 ms | low | low |
| Cache the first page | 350 ms | medium | **stale results** |
| Move to a search engine | 120 ms | high | migration |

### Recommendation

1. Ship the covering index this week.
2. Cache the first page behind a flag.

- [x] Measure the baseline
- [ ] Agree on the freshness budget
- [ ] Decide who owns the cache
  - Platform has the on-call
  - Search knows the invalidation rules

> A cache without an owner is an outage with a delay.

## Rollout

```sql
CREATE INDEX CONCURRENTLY candidates_search_idx
    ON candidates (company_id, updated_at DESC)
    INCLUDE (name, headline);
```

---

Open questions live in ~~the old doc~~ this file.
