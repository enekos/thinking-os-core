#!/bin/bash
# Offline integration test for the release installer and updater.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
TEMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/thinking-os-install-test.XXXXXX")"
trap 'rm -rf "$TEMP_DIR"' EXIT

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) TARGET=x86_64-unknown-linux-gnu ;;
  Darwin-arm64|Darwin-aarch64) TARGET=aarch64-apple-darwin ;;
  *) printf 'test-install.sh: unsupported test host %s\n' "$(uname -sm)" >&2; exit 1 ;;
esac

RELEASES="$TEMP_DIR/releases"
TEST_HOME="$TEMP_DIR/home"
FAKE_BIN="$TEMP_DIR/fake-bin"
mkdir -p "$RELEASES" "$TEST_HOME" "$FAKE_BIN"

cat > "$FAKE_BIN/gh" <<'EOF'
#!/bin/bash
set -euo pipefail
if [ "${1:-}" = auth ]; then exit 0; fi
if [ "${1:-}" = api ] && [ "${2:-}" = user ]; then printf 'test-user\n'; exit 0; fi
if [ "${1:-}" = api ]; then printf 'v%s\n' "${THINKING_OS_LATEST_VERSION#v}"; exit 0; fi
exit 2
EOF
cat > "$FAKE_BIN/cargo" <<EOF
#!/bin/bash
printf called > "$TEMP_DIR/cargo-called"
exit 99
EOF
cat > "$FAKE_BIN/rustc" <<EOF
#!/bin/bash
printf called > "$TEMP_DIR/rustc-called"
exit 99
EOF
chmod +x "$FAKE_BIN/"*

make_release() {
  local version="$1"
  local package="thinking-os-core-$version-$TARGET"
  local bundle="$TEMP_DIR/build/$package"
  local release_dir="$RELEASES/v$version"
  mkdir -p "$bundle/bin" "$release_dir"
  cp "$ROOT/install.sh" "$ROOT/VERSION" "$bundle/"
  printf '%s\n' "$version" > "$bundle/VERSION"
  printf '%s\n' "$TARGET" > "$bundle/TARGET"
  printf 'test-commit-%s\n' "$version" > "$bundle/COMMIT"
  cp -R "$ROOT/skills" "$ROOT/template" "$ROOT/deploy" "$bundle/"
  cp "$ROOT/packaging/thinking-os.sh" "$bundle/bin/thinking-os"
  if [ "$version" = 0.0.2 ]; then
    printf '%s\n' 'upstream addition' > "$bundle/template/concepts/upstream-new.md"
  fi
  for tool in sare zaindu ikusi; do
    cat > "$bundle/bin/$tool" <<EOF
#!/bin/bash
set -euo pipefail
if [ "\${1:-}" = --version ] || [ "\${1:-}" = -V ]; then
  printf '%s %s\n' '$tool' '$version'
  exit 0
fi
root="\${THINKING_OS_ROOT:-\$HOME/thinking-os}"
case '$tool' in
  sare)
    case "\${1:-}" in
      build|extract|fuse|serve)
        echo "\$*" >> "$TEMP_DIR/unexpected-build"
        mkdir -p "\$root/graph/views"
        : > "\$root/graph/graph.sqlite3"
        : > "\$root/graph/graph.sqlite3-journal"
        ;;
    esac
    ;;
  zaindu)
    if [ "\$1" = migrate-inbox ]; then
      [ "\$#" = 3 ] && [ "\$2" = --root ] && [ "\$3" = "\$root" ] || exit 1
      : > "$TEMP_DIR/migrated"
    fi
    if [ "\${1:-}" = poll ]; then
      mkdir -p "\$root/graph"
      : > "\$root/graph/events.sqlite3"
      : > "\$root/graph/events.sqlite3-journal"
      : > "\$root/graph/events.sqlite3.lock"
    fi
    printf 'poll complete\\n'
    ;;
  *) printf '%s ok\\n' '$tool' ;;
esac
EOF
    chmod +x "$bundle/bin/$tool"
  done
  chmod +x "$bundle/install.sh" "$bundle/bin/thinking-os"
  tar -czf "$release_dir/$package.tar.gz" -C "$TEMP_DIR/build" "$package"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$release_dir" && sha256sum "$package.tar.gz") > "$release_dir/SHA256SUMS"
  else
    (cd "$release_dir" && shasum -a 256 "$package.tar.gz") > "$release_dir/SHA256SUMS"
  fi
}

run_installed() {
  env \
    HOME="$TEST_HOME" \
    PATH="$FAKE_BIN:/usr/bin:/bin" \
    THINKING_OS_BIN_DIR="$TEST_HOME/bin" \
    THINKING_OS_DATA_DIR="$TEST_HOME/data" \
    THINKING_OS_CONFIG_DIR="$TEST_HOME/config" \
    THINKING_OS_RELEASE_BASE_URL="file://$RELEASES" \
    THINKING_OS_ROOT="$TEST_HOME/wiki" \
    THINKING_OS_LATEST_VERSION="$LATEST_VERSION" \
    GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.invalid \
    GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.invalid \
    "$@"
}

fail() { printf 'test-install.sh: %s\n' "$1" >&2; exit 1; }
assert_file() { [ -f "$1" ] || fail "missing file $1"; }
assert_link() { [ -L "$1" ] || fail "missing symlink $1"; }

LATEST_VERSION=v0.0.1
make_release 0.0.1
cat "$ROOT/install.sh" | run_installed bash -s -- --wiki "$TEST_HOME/wiki" --no-timer > "$TEMP_DIR/install.log" 2>&1 || {
  cat "$TEMP_DIR/install.log" >&2
  fail 'initial binary installation failed'
}
[ ! -e "$TEMP_DIR/cargo-called" ] || fail 'binary installation invoked cargo'
[ ! -e "$TEMP_DIR/rustc-called" ] || fail 'binary installation invoked rustc'
assert_link "$TEST_HOME/data/current"
assert_link "$TEST_HOME/bin/sare"
assert_link "$TEST_HOME/bin/zaindu"
assert_link "$TEST_HOME/bin/ikusi"
assert_link "$TEST_HOME/bin/thinking-os"
case "$(readlink "$TEST_HOME/.claude/skills/graph")" in
  */current/skills/graph) ;;
  *) fail 'skills are not linked through the active release' ;;
esac
assert_file "$TEST_HOME/wiki/graph/ontology.yaml"
assert_file "$TEST_HOME/config/install.conf"
grep -qx 'build_policy: confirm' "$TEST_HOME/wiki/os.yaml" || fail 'missing build confirmation policy'
printf 'build_policy: disabled\n' > "$TEST_HOME/wiki/os.yaml"
check_event_files() {
  [ ! -e "$TEMP_DIR/unexpected-build" ] || fail "installer ran a graph command: $(cat "$TEMP_DIR/unexpected-build")"
  for suffix in '' -journal -shm -wal .lock; do
    git -C "$TEST_HOME/wiki" check-ignore -q "graph/events.sqlite3$suffix" || fail "unignored SQLite file $suffix"
  done
  git -C "$TEST_HOME/wiki" ls-files --error-unmatch graph/claims.sqlite3 >/dev/null || fail "missing tracked claims"
  for suffix in '' -journal -shm -wal .lock; do
    git -C "$TEST_HOME/wiki" check-ignore -q "graph/graph.sqlite3$suffix" || fail "unignored graph file $suffix"
  done
  [ -z "$(git -C "$TEST_HOME/wiki" ls-files 'graph/events.sqlite3*')" ] || fail 'SQLite files tracked'
}
check_event_files
[ ! -e "$TEST_HOME/wiki/inbox" ] || fail 'new wiki has a file inbox'
mkdir -p "$TEST_HOME/wiki/inbox/events"
legacy=inbox/events/2026-01-03.md
printf '%s\n' '- [ ] legacy' > "$TEST_HOME/wiki/$legacy"
run_installed git -C "$TEST_HOME/wiki" add -f -- "$legacy"
run_installed git -C "$TEST_HOME/wiki" commit -qm 'tracked inbox before upgrade' -- "$legacy"
printf '%s\n' '- [x] owner edit' > "$TEST_HOME/wiki/$legacy"
printf 'local-ignore\n' > "$TEST_HOME/wiki/.gitignore"
printf '\n# custom timer hook\n' >> "$TEST_HOME/wiki/scripts/zaindu-poll.sh"
mkdir -p "$TEST_HOME/wiki/graph/events"
printf 'history\n' > "$TEST_HOME/wiki/graph/events/2026-01.tsv"
run_installed "$TEST_HOME/bin/sare" --version | grep -q '0.0.1' || fail 'wrong initial tool version'
case "$(run_installed "$TEST_HOME/bin/thinking-os" version)" in
  *v0.0.1*) ;;
  *) fail 'wrong manager version' ;;
esac

printf 'personal notes\n' > "$TEST_HOME/wiki/notes.md"
printf 'personal instructions\n' > "$TEST_HOME/wiki/CLAUDE.md"
rm -f "$TEST_HOME/.claude/skills/setup"
mkdir -p "$TEST_HOME/.claude/skills/setup"
printf 'local skill\n' > "$TEST_HOME/.claude/skills/setup/local.txt"

# Simulate a binary and skill shipped only in the previous release.
touch "$TEST_HOME/data/current/bin/retired"
mkdir "$TEST_HOME/data/current/skills/retired"
ln -s "$TEST_HOME/data/current/bin/retired" "$TEST_HOME/bin/retired"
ln -s "$TEST_HOME/data/current/skills/retired" "$TEST_HOME/.claude/skills/retired"
ln -s "$TEST_HOME/elsewhere" "$TEST_HOME/bin/personal"

make_release 0.0.2
LATEST_VERSION=v0.0.2
run_installed "$TEST_HOME/bin/thinking-os" update > "$TEMP_DIR/update.log" 2>&1 || {
  cat "$TEMP_DIR/update.log" >&2
  fail 'release update failed'
}
run_installed "$TEST_HOME/bin/sare" --version | grep -q '0.0.2' || fail 'update did not activate the new tool'
assert_file "$TEST_HOME/wiki/concepts/upstream-new.md"
check_event_files
assert_file "$TEMP_DIR/migrated"
grep -qx 'build_policy: disabled' "$TEST_HOME/wiki/os.yaml" || fail "overwrote the build policy"
grep -Fqx -- '- [x] owner edit' "$TEST_HOME/wiki/$legacy" || fail 'changed a legacy inbox file'
git -C "$TEST_HOME/wiki" check-ignore -q inbox/events/2026-01-04.md || fail 'unignored legacy inbox'
git -C "$TEST_HOME/wiki" show "HEAD:$legacy" | grep -Fqx -- '- [ ] legacy' || fail 'autocommit includes the inbox'
grep -qx 'local-ignore' "$TEST_HOME/wiki/.gitignore" || fail 'removed local ignores'
grep -q 'custom timer hook' "$TEST_HOME/wiki/scripts/zaindu-poll.sh" || fail 'lost custom timer hook'
grep -qx history "$TEST_HOME/wiki/graph/events/2026-01.tsv" || fail 'changed historical events'
[ -z "$(git -C "$TEST_HOME/wiki" ls-files 'graph/events/*')" ] || fail 'autocommit still includes legacy history'
[ "$(cat "$TEST_HOME/wiki/notes.md")" = 'personal notes' ] || fail 'update changed a personal page'
[ "$(cat "$TEST_HOME/wiki/CLAUDE.md")" = 'personal instructions' ] || fail 'update overwrote CLAUDE.md'
[ "$(cat "$TEST_HOME/.claude/skills/setup/local.txt")" = 'local skill' ] || fail 'update replaced a local skill'
[ ! -L "$TEST_HOME/bin/retired" ] || fail 'obsolete binary link survived update'
[ ! -L "$TEST_HOME/.claude/skills/retired" ] || fail 'obsolete skill link survived update'
assert_link "$TEST_HOME/bin/personal"
grep -q 'SAVED_TIMER=0' "$TEST_HOME/config/install.conf" || fail 'update did not preserve --no-timer'
case "$(run_installed "$TEST_HOME/bin/thinking-os" update --check)" in
  *'up to date'*) ;;
  *) fail 'update --check did not recognize the active release' ;;
esac

# An older updater can pass saved opt-outs to the bundled installer.
run_installed "$TEST_HOME/data/current/install.sh" --from-bundle --no-retired > "$TEMP_DIR/legacy.log" 2>&1 || {
  cat "$TEMP_DIR/legacy.log" >&2
  fail 'legacy bundle upgrade failed'
}
if run_installed "$ROOT/install.sh" --no-retired > "$TEMP_DIR/unknown.log" 2>&1; then
  fail 'standalone installer accepted an unknown flag'
fi

make_release 0.0.3
printf 'tampered\n' >> "$RELEASES/v0.0.3/thinking-os-core-0.0.3-$TARGET.tar.gz"
LATEST_VERSION=v0.0.3
if run_installed "$TEST_HOME/bin/thinking-os" update > "$TEMP_DIR/bad-update.log" 2>&1; then
  fail 'checksum failure unexpectedly activated a release'
fi
run_installed "$TEST_HOME/bin/sare" --version | grep -q '0.0.2' || fail 'checksum failure changed the active release'
[ "$(cat "$TEST_HOME/wiki/notes.md")" = 'personal notes' ] || fail 'failed update changed the wiki'

printf 'ok: binary install, persisted update, wiki protection, checksum rollback\n'
