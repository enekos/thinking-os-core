#!/bin/bash
set -uo pipefail
export PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin"

WIKI="$(dirname "$(dirname "$(realpath "$0")")")"
CRATE="$WIKI/tools"
FIX="$CRATE/tests/fixtures"
TARGET="$(cargo metadata --manifest-path "$WIKI/tools/Cargo.toml" --format-version 1 --no-deps 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
SARE="$TARGET/debug/sare"
BIN="$(cargo metadata --manifest-path "$CRATE/Cargo.toml" --format-version 1 --no-deps 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/debug/zaindu"
PASS=0; FAIL=0

ok()   { PASS=$((PASS+1)); printf '  ok   %s\n' "$1"; }
bad()  { FAIL=$((FAIL+1)); printf '  FAIL %s\n' "$1"; [ $# -gt 1 ] && printf '       %s\n' "$2"; }
is()   { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1" "want [$3] got [$2]"; fi; }
has()  { if printf '%s' "$2" | grep -qF -- "$3"; then ok "$1"; else bad "$1" "missing [$3]"; fi; }
hasnt(){ if printf '%s' "$2" | grep -qF -- "$3"; then bad "$1" "unexpected [$3]"; else ok "$1"; fi; }

seed_root() {
  local root="$1"
  mkdir -p "$root/graph" "$root/projects"
  cp "$WIKI/template/graph/ontology.yaml" "$root/graph/"
  for p in alpha-app beta-app gamma-app delta-app; do
    printf '%s\ntitle: %s\n%s\n' '---' "$p" '---' > "$root/projects/$p.md"
    "$SARE" edge add "$p" LIVES_IN gh:join-com/data --root "$root" || return 1
  done
  "$SARE" build pages --root "$root" > "$root/seed.log"
}

poll() {
  local root="$1"; shift
  "$BIN" poll --root "$root" --json "$@"
}

# fixtures are frozen in time: widen the merged/closed window so they never age out
fixture_poll() {
  local root="$1"; shift
  ZAINDU_LOGIN=enekos poll "$root" --since-days 36500 --fixture "$@"
}

kinds() { python3 -c 'import json,sys; print(" ".join(sorted(e["kind"] for e in json.load(sys.stdin)["events"])))'; }
field() { python3 -c "import json,sys; print(json.load(sys.stdin)[\"$1\"])"; }

echo "building"
cargo build --manifest-path "$CRATE/Cargo.toml" 2>&1 | tail -2
[ -x "$BIN" ] || { echo "no binary at $BIN"; exit 1; }

echo
echo "unit tests"
cargo test --manifest-path "$CRATE/Cargo.toml" 2>&1 | tail -3

echo
echo "e2e / offline — fixtures through the whole chain"
TEMP_ROOT=$(mktemp -d)
trap 'rm -rf "$TEMP_ROOT"' EXIT
ROOT="$TEMP_ROOT/offline"
seed_root "$ROOT"

OUT=$(fixture_poll "$ROOT" "$FIX/1-before.json")
is "first run seeds, emits nothing" "$(printf '%s' "$OUT" | field seeded)" "True"
is "  and watches the whole fixture" "$(printf '%s' "$OUT" | field watched)" "5"
is "  with no events" "$(printf '%s' "$OUT" | kinds)" ""

OUT=$(fixture_poll "$ROOT" "$FIX/2-after.json")
is "second poll fires one event per real transition" "$(printf '%s' "$OUT" | kinds)" \
   "pr.approved pr.changes_requested pr.checks_red pr.closed pr.merged pr.review_requested"

OUT=$(fixture_poll "$ROOT" "$FIX/2-after.json")
is "the same state again is silent" "$(printf '%s' "$OUT" | kinds)" ""

OUT=$(fixture_poll "$ROOT" "$FIX/3-recovered.json")
is "a recovery fires once" "$(printf '%s' "$OUT" | kinds)" "pr.checks_green"

query() {
  python3 - "$1/graph/${3:-events}.sqlite3" "$2" <<'PYSQL'
import sqlite3, sys
from pathlib import Path
db = sqlite3.connect(Path(sys.argv[1]).as_uri() + '?mode=ro', uri=True)
print(db.execute(sys.argv[2]).fetchone()[0])
PYSQL
}

is "the database has one row per transition" "$(query "$ROOT" "select count(*) from events")" "7"
is "a merge is keyed by graph ID" "$(query "$ROOT" "select count(*) from events where subject_id='gh:join-com/data#7276' and kind='pr.merged'")" "1"
is "a recovery stays in SQLite" "$(query "$ROOT" "select count(*) from events where kind='pr.checks_green'")" "1"

INBOX=$("$BIN" proposals --root "$ROOT")
is "each actionable event becomes one open proposal" \
   "$(query "$ROOT" 'select count(*) from proposals where done=0 and archived=0')" "6"
is "the watcher creates no inbox files" "$(test -e "$ROOT/inbox" && echo present || echo absent)" "absent"
hasnt "recoveries stay out of the inbox" "$INBOX" "checks recovered"
has "a merge proposes the wiki bookkeeping" "$INBOX" "tick Next up, add a Recent log bullet"
has "the repo is resolved to its project page" "$INBOX" "[[alpha-app]]"
has "  and a monorepo's other claimants are counted, not listed" "$INBOX" "+2 more"
has "a review request names who is blocked" "$INBOX" "you are blocking @colleague"
has "a red check names the job" "$INBOX" "checks red: ci/circleci: test"
hasnt "a stale rerun is never reported red" "$INBOX" "lint-pr-title"

echo
echo "e2e / offline — the events reach the graph"
"$SARE" fuse --root "$ROOT" > "$ROOT/fuse.log" 2>&1
is "fusion accepts the watch source" "$?" "0"
MERGED=$(query "$ROOT" "select id || ' ' || title || ' ' || status from nodes where id='gh:join-com/data#7276'" graph)
has "a merged PR survives as a node" "$MERGED" "gh:join-com/data#7276"
has "  with its real title, not a placeholder" "$MERGED" "stop an unmatched anchor"
has "  and status merged" "$MERGED" "merged"
EDGES=$(query "$ROOT" "select group_concat(distinct rel) from edges" graph)
has "the PR keeps its repo edge" "$EDGES" "OPENED_IN"
has "the reviewer edge survives fusion" "$EDGES" "REVIEWS"
is "no watch edge is rejected" \
   "$(query "$ROOT" "select count(*) from rejected where evidence like '%zaindu%'" graph)" "0"

echo
echo "e2e / offline — the read commands"
has "events replays the ledger" "$("$BIN" events --root "$ROOT")" "pr.merged"
is "events filters by kind" "$("$BIN" events --root "$ROOT" --kind merged | wc -l | tr -d ' ')" "1"
has "proposals prints today's open boxes" "$("$BIN" proposals --root "$ROOT")" "- [ ]"
has "status reads the snapshot back" "$("$BIN" status --root "$ROOT")" "join-com/data#7280"

echo
echo "e2e / offline — Linear as a second source"
LIN="$TEMP_ROOT/linear"
seed_root "$LIN"
printf '%s\ntitle: importer\n%s\n' '---' '---' > "$LIN/projects/importer.md"
"$SARE" edge add importer TRACKS lin:project:76ed37275476 --root "$LIN"
"$SARE" build pages --root "$LIN" > "$LIN/seed.log"

OUT=$(fixture_poll "$LIN" "$FIX/linear-0-github-only.json")
is "a wiki without Linear watches no issues" "$(printf '%s' "$OUT" | field issues)" "0"

OUT=$(fixture_poll "$LIN" "$FIX/linear-1-before.json")
is "turning Linear on seeds the issues" "$(printf '%s' "$OUT" | field issues)" "3"
is "  without a burst of assignments" "$(printf '%s' "$OUT" | kinds)" ""

OUT=$(fixture_poll "$LIN" "$FIX/linear-2-after.json")
is "each issue transition fires once, beside the merge" "$(printf '%s' "$OUT" | kinds)" \
   "issue.assigned issue.commented issue.priority_raised issue.state_changed pr.merged"
has "the merge names the ticket and the state it is still in" "$OUT" "merged by @mergequeue · APP-12 (Code Review)"

OUT=$(fixture_poll "$LIN" "$FIX/linear-2-after.json")
is "the same issues again are silent" "$(printf '%s' "$OUT" | kinds)" ""

OUT=$(fixture_poll "$LIN" "$FIX/linear-3-done.json")
is "finishing a blocker completes one issue and frees the next" "$(printf '%s' "$OUT" | kinds)" \
   "issue.done issue.unblocked"

OUT=$(fixture_poll "$LIN" "$FIX/linear-0-github-only.json")
is "a poll that could not read Linear keeps the last issues" "$(printf '%s' "$OUT" | field issues)" "4"
is "  and invents no events" "$(printf '%s' "$OUT" | kinds)" ""

LIN_INBOX=$("$BIN" proposals --root "$LIN")
has "an issue event is filed under the page that tracks its project" "$LIN_INBOX" "assigned APP-15 · [[importer]]"
has "  and says what the ticket is" "$LIN_INBOX" "new ticket (Todo · high): Importer retries forever on a 429"
has "a merge asks for its ticket to be checked" "$LIN_INBOX" "check APP-12 (Code Review)"
has "a comment names who is waiting" "$LIN_INBOX" "@colleague commented"
hasnt "plain state moves stay out of the inbox" "$LIN_INBOX" "moved APP-12"
is "a merge links its Linear issue" "$(query "$LIN" "select state from event_issues where issue_id='APP-12'")" "Code Review"
is "a Linear move is queryable" "$(query "$LIN" "select count(*) from events where source='linear_issue' and kind='issue.state_changed'")" "1"
is "events filters by an issue kind" "$("$BIN" events --root "$LIN" --kind done | wc -l | tr -d ' ')" "1"
has "status lists the open issues" "$("$BIN" status --root "$LIN")" "APP-15"

if [ "${ZAINDU_E2E_OFFLINE:-0}" = "1" ]; then
  echo; echo "live leg skipped (ZAINDU_E2E_OFFLINE=1)"
else
  echo
  echo "e2e / live — real GitHub, real state"
  LIVE="$TEMP_ROOT/live"
  seed_root "$LIVE"

  OUT=$(poll "$LIVE")
  RC=$?
  is "a live poll succeeds" "$RC" "0"
  WATCHED=$(printf '%s' "$OUT" | field watched)
  if [ "${WATCHED:-0}" -gt 0 ]; then ok "  and watches $WATCHED real PRs"; else bad "  and watches real PRs" "watched=$WATCHED"; fi
  is "  seeding, so it stays silent" "$(printf '%s' "$OUT" | field seeded)" "True"

  OUT=$(poll "$LIVE")
  is "an immediate second live poll is silent" "$(printf '%s' "$OUT" | kinds)" ""

  python3 - "$LIVE/graph/events.sqlite3" <<'PY'
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
s = json.loads(db.execute("select snapshot_json from watch_state").fetchone()[0])
for pr in s["prs"].values():
    pr["lifecycle"] = "open"
    pr["review"] = "none"
    pr["review_by"] = []
    pr["checks"] = "green"
    pr["failing"] = []
    pr["review_requested_of_me"] = False
with db:
    db.execute("update watch_state set snapshot_json=?", (json.dumps(s),))
PY
  OUT=$(poll "$LIVE")
  COUNT=$(printf '%s' "$OUT" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["events"]))')
  if [ "${COUNT:-0}" -gt 0 ]; then ok "rewinding real state replays $COUNT real transitions"; else bad "rewinding real state replays transitions" "0 events"; fi
  KINDS=$(printf '%s' "$OUT" | kinds)
  has "  including a real merge" "$KINDS" "pr.merged"
  LIVE_INBOX=$("$BIN" proposals --root "$LIVE")
  has "  written as proposals" "$LIVE_INBOX" "- [ ] "
  "$SARE" fuse --root "$LIVE" > "$LIVE/fuse.log" 2>&1
  is "  and fused into a real graph" "$?" "0"
  REAL_MERGED=$(query "$LIVE" "select count(*) from nodes where type='pr' and status='merged' and title<>''" graph)
  if [ "${REAL_MERGED:-0}" -gt 0 ]; then ok "  $REAL_MERGED merged PRs now carry a title in SQLite"; else bad "merged PRs carry a title" "none found"; fi
fi

echo
echo "$PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
