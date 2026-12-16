#!/bin/bash
# Package the core installer and standalone Begira from already-built binaries.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
VERSION="$(cat "$ROOT/VERSION")"
OUT="$ROOT/dist"
TARGET=""

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --target) TARGET="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    -h|--help)
      printf 'usage: %s [--version X.Y.Z] [--target TARGET] [--out DIR]\n' "$0"
      exit 0
      ;;
    *) printf 'build-release.sh: unknown flag %s\n' "$1" >&2; exit 2 ;;
  esac
done

case "$VERSION" in
  ''|*[!0-9A-Za-z.-]*)
    printf 'build-release.sh: invalid version %s\n' "$VERSION" >&2
    exit 2
    ;;
esac
VERSION="${VERSION#v}"
if [ -n "$TARGET" ]; then
  case "$TARGET" in
    *[!0-9A-Za-z_.-]*)
      printf 'build-release.sh: invalid target %s\n' "$TARGET" >&2
      exit 2
      ;;
  esac
fi
if [ -z "$TARGET" ]; then
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) TARGET=x86_64-unknown-linux-gnu ;;
    Darwin-arm64|Darwin-aarch64) TARGET=aarch64-apple-darwin ;;
    *) printf 'build-release.sh: unsupported host %s\n' "$(uname -sm)" >&2; exit 1 ;;
  esac
fi

PACKAGE="thinking-os-core-$VERSION-$TARGET"
mkdir -p "$OUT"
work="$(mktemp -d "$OUT/.build.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
STAGING="$work/$PACKAGE"
mkdir -p "$STAGING/bin"

begira="$ROOT/begira/target/release/begira"
[ -x "$begira" ] || { printf 'build-release.sh: missing begira; make build-begira\n' >&2; exit 1; }
for tool in sare zaindu ikusi; do
  binary="$ROOT/tools/target/release/$tool"
  [ -x "$binary" ] || { printf 'build-release.sh: missing %s; cargo build --release --locked --manifest-path tools/Cargo.toml\n' "$binary" >&2; exit 1; }
  cp "$binary" "$STAGING/bin/$tool"
done

cp "$ROOT/packaging/thinking-os.sh" "$STAGING/bin/thinking-os"
cp "$ROOT/install.sh" "$STAGING/"
printf '%s\n' "$VERSION" > "$STAGING/VERSION"
# Tests write ignored graph caches under template/. Ship only committed inputs
# and keep macOS resource forks out of the platform archives.
export COPYFILE_DISABLE=1
commit="$(git -C "$ROOT" rev-parse HEAD)"
git -C "$ROOT" archive --format=tar "$commit" -- skills template deploy | tar -xf - -C "$STAGING"
printf '%s\n' "$TARGET" > "$STAGING/TARGET"
printf '%s\n' "$commit" > "$STAGING/COMMIT"
chmod +x "$STAGING/install.sh" "$STAGING/bin/"*

# Keep the reader independent of the wiki installer and optional Rex listener.
reader="begira-$VERSION-$TARGET"
mkdir -p "$work/$reader"
cp "$begira" "$ROOT/begira/README.md" "$STAGING"/{VERSION,TARGET,COMMIT} "$work/$reader/"
chmod +x "$work/$reader/begira"

archive() {
  local name="$1" file="$OUT/$1.tar.gz"
  tar -czf "$file" -C "$work" "$name"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$OUT" && sha256sum "$name.tar.gz") > "$file.sha256"
  else
    (cd "$OUT" && shasum -a 256 "$name.tar.gz") > "$file.sha256"
  fi
  printf '%s\n' "$file"
}
archive "$PACKAGE"
archive "$reader"
