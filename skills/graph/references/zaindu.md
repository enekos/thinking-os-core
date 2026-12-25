# zaindu — the graph reacts to GitHub and Linear

**zaindu** (Basque: *to watch over*; `tools/src/watch/`) turns GitHub state
changes into graph input. A timer runs `scripts/zaindu-poll.sh` every 15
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
- One transaction saves the `watch_state` checkpoint, event batch and inbox
  rows in `proposals`. Each actionable event has one proposal. Manually captured
  notes and older checkboxes without event markers have no event ID.
- After commit the watcher updates the `watch` and `github-issues` snapshots
  in `graph/graph.sqlite3` for fusion. It retries failed graph writes on the
  next poll. The inbox is already available even if a graph write fails.
- The timer logs counts and warnings. Hourly Git commits cover only generated
  reports and the index. Use `--root DIR` to choose a wiki.

## Working through the inbox

```bash
zaindu proposals                         # open items today (UTC), ID first
zaindu proposals --date 2026-12-01 --all # include done and archived items
zaindu proposals --add "Review the release notes"
zaindu proposals --edit 42 --text "Review the final release notes"
zaindu proposals --done 42
zaindu proposals --archive 42
zaindu proposals --reopen 42              # clear both completion and archive
```

IDs are local to the wiki. These commands leave remote issues and wiki pages
unchanged. The briefing includes up to 100 open items from the latest 30 proposal dates,
with up to 8,192 characters per item.

## Upgrading an existing inbox

Stop old writers and back up the wiki. The installer runs `zaindu migrate-inbox`
for existing inboxes. A first write also upgrades a version 1 database.
Read commands and dry runs never migrate. Older binaries cannot use version 2.

- Daily `inbox/events/YYYY-MM-DD.md` checkboxes keep their text and checked
  state. A marked checkbox takes precedence over a queued copy of its event.
  Unmarked duplicates remain separate. Dated Markdown and gzip files in
  `inbox/events/archive/` stay archived.
- Each nonempty top-level `inbox/*.md` or `inbox/*.txt` becomes a capture on
  the import date. The `inbox_imports` table preserves each original path and
  its exact bytes, including annotations and timeline lines. The importer
  accepts up to 32 MiB of input per batch and 32 MiB per decompressed file.
  Legacy monthly event TSVs and JSON checkpoints stay untouched.
- Check several dates with `zaindu proposals --date YYYY-MM-DD --all`. Make
  a verified backup as described below. To remove the imported files, run
  `zaindu migrate-inbox --remove-files` and review any tracked deletions in Git.
  The command compares files with their committed copies before removal.
  Unchanged files can be imported again without duplicating entries or
  overwriting later edits. If a file changed, reconcile it before retrying.

## Backup and restore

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
with `zaindu status --root DIR`, `zaindu events --root DIR` and
`zaindu proposals --all --root DIR`. To restore,
pause the timer and close readers, move the current database and sidecars
aside, and install the verified copy. Review `zaindu poll --dry-run` before
resuming. A backup can only recover history through its snapshot time.

## Observations

Seven event kinds: `pr.merged`, `pr.approved`, `pr.changes_requested`,
`pr.checks_red`, `pr.checks_green`, `pr.closed`, `pr.review_requested`.

GitHub Issues and optional Linear add `issue.assigned`, `issue.state_changed`
(timeline only), `issue.done`, `issue.unblocked`, `issue.priority_raised`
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
zaindu status             # the watched set: PRs, then open issues by priority
```

Filters combine. The date is inclusive at UTC midnight. The command prints
the latest matching events in chronological order, 40 by default. Green checks
and plain issue state changes appear in the database timeline only.

## Watcher rules

1. **An event only proposes work.** `/today` ranks local inbox entries.
   The watcher leaves your pages alone.
2. **`watch` is the only source that sees a PR after it closes.**
   `sare extract github` lists open PRs only, so a merged PR would decay into a
   blank placeholder. Fusion reads the SQLite `watch` snapshot for exactly that.
3. **Two GitHub fields lie, so zaindu derives both.** `statusCheckRollup.state`
   stays `FAILURE` after a failed check is re-run green, and `reviewDecision` is
   null unless branch protection requires a review. Red is computed per check
   name (a name with a later `SUCCESS` is not failing) and approval is read off
   `latestReviews`. Both are covered by tests in `tools/src/watch/gh.rs`.

## Action review

`zaindu approvals` lists up to 100 open requests from local task runs.
The owner can use `--approve TOKEN`, `--reject TOKEN`, or
`--edit TOKEN --action FILE`. Edits replace the action and require a new
decision. The CLI records decisions locally. The coordinator must claim
the exact reviewed operation and reconcile uncertain external outcomes.
