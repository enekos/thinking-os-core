#!/bin/bash
# Keep the optional Rex listener separate from the wiki installer.
set -euo pipefail

cd "$(dirname "$0")"
label=com.thinking-os.begira
domain="gui/$(id -u)"
plist="$HOME/Library/LaunchAgents/$label.plist"
bin="$HOME/.local/bin/begira"

stop_watcher() {
    if launchctl print "$domain/$label" > /dev/null 2>&1; then
        launchctl bootout "$domain/$label"
    fi
}

if [[ $(uname -s) != Darwin ]]; then
    echo "Use begira watch directly on other Unix systems." >&2
    exit 1
fi

case "${1:-}" in
    disable)
        stop_watcher
        rm -f "$plist"
        echo "Disabled the Rex listener. The standalone reader is still installed."
        exit 0
        ;;
    enable) ;;
    *) echo "Usage: $0 enable | disable" >&2; exit 2 ;;
esac

rex=$(command -v rex) || { echo "Install the Rex CLI first." >&2; exit 1; }
gh=$(command -v gh) || { echo "Install GitHub CLI first." >&2; exit 1; }
gh auth status --active --hostname github.com >/dev/null
cargo install --locked --path . --root "$HOME/.local"

# Use the stable Rex path (which may contain spaces). A launch agent starts
# without the paths set up by the user's interactive shell.
mkdir -p "$(dirname "$plist")"
tmp=$(mktemp "$plist.XXXXXX")
trap 'rm -f "$tmp"' EXIT
plutil -create xml1 "$tmp"
plutil -insert Label -string "$label" "$tmp"
plutil -insert ProgramArguments -array "$tmp"
plutil -insert ProgramArguments.0 -string "$bin" "$tmp"
plutil -insert ProgramArguments.1 -string watch "$tmp"
plutil -insert EnvironmentVariables -dictionary "$tmp"
plutil -insert EnvironmentVariables.PATH -string "$(dirname "$rex"):$(dirname "$gh"):/usr/bin:/bin:/usr/sbin:/sbin" "$tmp"
plutil -insert KeepAlive -bool YES "$tmp"
plutil -insert ThrottleInterval -integer 15 "$tmp"
plutil -insert ProcessType -string Background "$tmp"
plutil -lint "$tmp" >/dev/null
stop_watcher
mv "$tmp" "$plist"
launchctl bootstrap "$domain" "$plist"
echo "Installed $bin and enabled the Rex listener."
