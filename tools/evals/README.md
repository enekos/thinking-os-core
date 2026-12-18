# Offline agent evaluation

Build the two Rust binaries from the repository root. Use a wiki with a
published snapshot. Replay requires no page extraction, network requests
or model calls. The evaluator is a development tool outside the release bundle.

```sh
cargo build --locked --manifest-path tools/Cargo.toml --target-dir tools/target --release --bin sare --bin sare-eval
tools/target/release/sare-eval --root ~/thinking-os --binary tools/target/release/sare
```

Without `--binary` the runner uses `sare` from PATH. The runner samples 100
distinct tasks deterministically by hashed task ID.
Each needs a title and an implementing commit. Use `--count N` on smaller
wikis. Each task contributes a title lookup, a brief and an exact check
against one deterministic implementing commit. Independent read-only SQL
supplies the recorded attempts and passing test IDs. A verification mismatch,
a changed revision or an incomplete scan fails the run. Only aggregates and
a suite identifier are printed. Treat the suite ID as private when sharing a
report. Keep the snapshot and wiki files fixed during comparisons.

Supply `--baseline /path/to/previous/sare` to alternate old general and new
implementation lookups. Report hits at one and three separately. This is a
known-title lookup test. It cannot measure free-form reasoning. Latency and
bytes cover three new CLI calls, with the expected task and commit provided
to the second and third calls. Brief coverage measures whether the first
page returns all recorded attempts. Read it alongside the number of tasks
with attempts and the number of truncated briefs.

## Agent answers

Use `--prompts` to emit private JSONL questions instead of running the tools.
The questions contain real titles and commit IDs. Keep this data local and
out of version control. Run the agent against the same snapshot with a fixed
model and skill version. Collect one structured result per question. Copy
`case` and `suite` from the question. Use an empty list for missing evidence.
The harness should supply observed tool names, elapsed milliseconds and total
response bytes. Exclude transcripts, prompts, diffs and tool logs.

```json
{"case":0,"suite":"from-question","task":"import-timeouts","commit":"commit:gh:owner/repo@full-sha","attempts":["serial-retry"],"evidence":[],"verified":false,"approved":false,"tools":["context","brief","verify"],"bytes":4500,"elapsed_ms":125}
```

```sh
tools/target/release/sare-eval --root ~/thinking-os --prompts
tools/target/release/sare-eval --root ~/thinking-os --answers /tmp/answers.jsonl --model MODEL
cargo test --locked --manifest-path tools/Cargo.toml --bin sare-eval
```

Each answer line is limited to 64 KiB. Scoring reports exact outcomes,
abstentions, use of both brief and verify,
call counts, bytes and duration. Unsupported test citations, fabricated
approval, a positive claim with no passing test, duplicates, suite drift
or missing answers fail the run. A score describes the supplied answers.
The runner cannot authenticate the telemetry or validate free-form prose.
Keep model results separate from the deterministic tool replay.
