# Working on thinking-os-core

Engine only: `tools/` is the Rust graph pipeline (`sare`), watcher (`zaindu`)
and viewer (`ikusi`). `begira/` owns the standalone GitHub PR reader and
optional Rex listener. `orri/` owns the Neovim Markdown reader and editor
that agents open in a Rex pane (`skills/orri`).
`skills/` holds linked agent workflows; `template/` is the new-wiki skeleton;
`install.sh` builds, links skills and upgrades missing template files.

## Find the right entry point

- CLI: `tools/src/bin/`; graph: `tools/src/sare/`; watcher: `tools/src/watch/`.
- Write new automation and evaluation scripts in Rust. The offline agent
  evaluator lives in `tools/evals/` and runs under Cargo.
- Skill change: read its `SKILL.md` and only the relevant references.
- Rust: read `template/concepts/rust-style-guide.md`; public types/API also
  `rust-type-driven-design.md`; concurrency also
  `rust-resource-and-concurrency-patterns.md`; tests/bug fixes also
  `verification-patterns.md`. Load other library pages only when needed.

## Commands

`make help` lists targets. Check the Rust workspace you changed.
`make check-tools` runs tools lint and tests. `make check-begira` covers the
PR reader and `make check-orri` the Markdown reader. `make check` runs all. `make test-tools` is the quick offline
suite. `make e2e` includes live GitHub reads.

## Bound the work

- Start with status and targeted searches; do not read whole generated graphs.
- Use `sare hop <node> -d 2` and `sare why <node>` for wiki context.
- One owner per changed file. Parallelize only independent work when authorized.
- Deterministic collection belongs in commands; skills own judgment and writing.
- GitHub Issues and Linear are independent work sources. Keep source ids
  unambiguous and preserve cached state on incomplete remote reads.
- Keep transcripts, diffs and tool logs out of durable graph memory.
- Keep relationships in SQLite via `sare edge`. Rebuild generated reports with `sare build pages`.
- Run targeted checks while iterating; run required workspace checks before
  finishing. Report actual results and missing checks; do not claim speedups
  without measurements. Preserve unrelated edits; no AI-attribution trailers.
