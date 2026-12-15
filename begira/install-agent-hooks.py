#!/usr/bin/env python3
"""Add or remove only Begira's PostToolUse entry in user agent settings."""
import argparse
import json
import os
from pathlib import Path
import tempfile


COMMAND = '"$HOME/.local/bin/begira" hook'
ENTRY = {
    "matcher": "^Bash$",
    "hooks": [{"type": "command", "command": COMMAND, "async": True, "timeout": 5}],
}


def configure(path, enable):
    path = path.resolve()
    original = path.read_bytes() if path.exists() else None
    data = json.loads(original) if original is not None else {}
    hooks = data.get("hooks", {})
    entries = hooks.get("PostToolUse", [])
    if not isinstance(entries, list):
        raise ValueError(f"Expected a PostToolUse array in {path}")
    if enable == (ENTRY in entries):
        return
    if enable:
        entries.append(ENTRY)
    else:
        entries.remove(ENTRY)
    if entries:
        hooks["PostToolUse"] = entries
    else:
        hooks.pop("PostToolUse", None)
    if hooks:
        data["hooks"] = hooks
    else:
        data.pop("hooks", None)

    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as out:
        tmp = Path(out.name)
        out.write((json.dumps(data, ensure_ascii=False, indent=2) + "\n").encode())
    try:
        if original is not None:
            if original != path.read_bytes():
                raise RuntimeError(f"{path} changed during setup. Retry the command.")
            with tempfile.NamedTemporaryFile(dir=path.parent, prefix=path.name + ".begira-backup-", delete=False) as backup:
                backup.write(original)
                print(f"Saved previous settings to {backup.name}")
        os.replace(tmp, path)
        print(f"Updated {path}")
    finally:
        if tmp.exists():
            tmp.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["enable", "disable"])
    parser.add_argument("--agent", choices=["claude", "codex", "both"], default="both")
    args = parser.parse_args()
    enable = args.action == "enable"
    if enable and not os.access(Path.home() / ".local/bin/begira", os.X_OK):
        parser.error("Install Begira in ~/.local/bin first")
    if args.agent in ("claude", "both"):
        configure(Path(os.getenv("CLAUDE_CONFIG_DIR", Path.home() / ".claude")) / "settings.json", enable)
    if args.agent in ("codex", "both"):
        configure(Path(os.getenv("CODEX_HOME", Path.home() / ".codex")) / "hooks.json", enable)
        if enable:
            print("Review and trust the Begira entry in Codex with /hooks.")


if __name__ == "__main__":
    main()
