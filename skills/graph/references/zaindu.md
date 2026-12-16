# zaindu — the graph reacts to GitHub and Linear

**zaindu** (Basque: *to watch over*; `tools/src/watch/`) turns GitHub state
changes into graph input. A timer runs `scripts/zaindu-poll.sh` every 5
minutes — a systemd user timer on Linux (`thinking-os-zaindu.timer`), launchd
on macOS. It is read-only against GitHub and Linear, writes nothing outside the
wiki, and sends no notifications.

## Storage and recovery

`graph/events.sqlite3` is local to each wiki. The first complete observation of
each source seeds it, even for an empty list. A failed or truncated source
keeps its last complete baseline. Concurrent writers report a busy poll.

- `events` stores each observed transition and its graph ID, scope, source,
  title, URL and detail. UTC timestamps record observation time. Integer IDs
  break ties in poll order. `event_issues` links merges to issues and records
  the evidence and issue state observed at merge time.
- `watch_state` stores one replaceable snapshot. A single transaction commits
  this checkpoint, the event batch and the `pending_proposals` queue.
- After commit, the watcher updates the `watch` and `github-issues` snapshots
  in `graph/graph.sqlite3` for fusion. It delivers actionable changes to
  `inbox/events/YYYY-MM-DD.md`. Keep the hidden event marker when editing a
  checkbox so a retry can recognize it. A failed write is retried at the
  beginning of the next poll, even if the remote fetch fails.
- The timer logs counts and warnings. Hourly Git commits include proposals
  and generated reports. Event history, graph snapshots, journals and locks stay local.
- The SQLite cutover starts fresh. Existing TSVs, archives and
  `scripts/.gh-watch-state.json` are left untouched. `--root` selects a wiki
  and its database. The former `--state` override is gone.

Schedule an independent backup outside the checkout. With the optional
SQLite CLI, use a fresh destination in a private backup directory.

```bash
umask 077
mkdir -p "$HOME/.local/share/thinking-os/backups"
file="$HOME/.local/share/thinking-os/backups/events-$(date -u +%Y%m%dT%H%M%SZ).sqlite3"
sqlite3 -readonly graph/events.sqlite3 ".backup '$file'"
sqlite3 -readonly "$file" 'PRAGMA integrity_check; PRAGMA foreign_key_check;'
```

Expect only `ok`. Test the copy in a temporary wiki at `graph/events.sqlite3`
with `zaindu status --root DIR` and `zaindu events --root DIR`. To restore,
pause the timer and close readers, move the current database and sidecars
aside, and install the verified copy. Review `zaindu poll --dry-run` before
resuming. A backup can only recover history through its snapshot time.

## Observations

Seven event kinds: `pr.merged`, `pr.approved`, `pr.changes_requested`,
`pr.checks_red`, `pr.checks_green`, `pr.closed`, `pr.review_requested`.

For GitHub Issues and optional Linear, six more: `issue.assigned`, `issue.state_changed` (a timeline
line, not a box), `issue.done`, `issue.unblocked`, `issue.priority_raised`
(to high or urgent only), `issue.commented` (someone else's comment, never
your own). A `pr.merged` then also names the ticket it implements and the
state Linear still has it in — see `linear.md`.

```bash
zaindu poll --dry-run     # what would fire, touching nothing
zaindu poll --seed        # first run: record the current state, emit nothing
zaindu events --kind merged --limit 40
zaindu events --subject 'gh:acme/app#42' --since 2026-12-01
zaindu events --subject 'gh:acme/app/issues/42'
zaindu events --subject APP-42
zaindu proposals          # today's open boxes
zaindu status             # the watched set: PRs, then open issues by priority
```

Filters combine. The date is inclusive at UTC midnight. The command prints
the latest matching events in chronological order, 40 by default. Green checks
and plain issue state changes appear in the database timeline only.

Three rules this obeys:

1. **An event proposes; it never edits.** A box in `inbox/events/` is work for
   `/today` to rank or for you to do. Nothing in the wiki changes on its own.
2. **`watch` is the only source that sees a PR after it closes.**
   `sare extract github` lists open PRs only, so a merged PR would decay into a
   blank placeholder. Fusion reads the SQLite `watch` snapshot for exactly that.
3. **Two GitHub fields lie, so zaindu derives both.** `statusCheckRollup.state`
   stays `FAILURE` after a failed check is re-run green, and `reviewDecision` is
   null unless branch protection requires a review. Red is computed per check
   name (a name with a later `SUCCESS` is not failing) and approval is read off
   `latestReviews`. Both are covered by tests in `tools/src/watch/gh.rs`.
