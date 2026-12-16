---
title: dormant projects
summary: "catch-all for repos that don't warrant their own page"
type: project
status: dormant
updated: 2026-11-17
---

# dormant

Projects that don't currently warrant their own page. `/today` ignores
everything here.

| project | path | last real activity | note |
|---|---|---|---|

## Promote

When one gets meaningful activity: create `projects/<name>.md` (copy
`example-project.md`), give it `summary:`, `status: active`, and `path:`. Record relationships
with `sare edge add`, remove its row here and run `sare build pages`.

## Demote

An active page with no commits in 90+ days and nothing in **Next up** moves here:
one row, then delete the page (git keeps it).
