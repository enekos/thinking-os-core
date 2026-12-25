#!/bin/bash
# zaindu commits GitHub and Linear transitions to graph/events.sqlite3.
# The same transaction saves actionable proposals. Log only counts and warnings.
# scripts/autocommit.sh commits generated views and the index hourly.
#
# Scheduled by install.sh: a systemd user timer on Linux, launchd on macOS,
# every 15 minutes.
set -uo pipefail
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

# A timer does not read your shell profile. Credentials the CLIs need from the
# environment (LINEAR_API_KEY, GH_TOKEN) go in this file, mode 600.
ENV_FILE="${THINKING_OS_ENV:-$HOME/.config/thinking-os/env}"
if [ -r "$ENV_FILE" ]; then
  set -a
  # shellcheck disable=SC1090
  . "$ENV_FILE"
  set +a
fi

export WIKI="${THINKING_OS_ROOT:-$(dirname "$(dirname "$(realpath "$0")")")}"
LOG="$WIKI/scripts/zaindu-poll.log"

OUT=$(zaindu poll --summary --root "$WIKI" 2>&1)
STATUS=$?
printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(printf '%s' "$OUT" | tr '\n' ' ')" >> "$LOG"
tail -n 500 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"
"$WIKI/scripts/autocommit.sh" >> "$LOG" 2>&1
exit $STATUS
