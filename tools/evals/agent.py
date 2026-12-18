"""Replay published tasks offline. Only --prompts prints wiki content."""
import argparse
import collections
import hashlib
import json
import math
from pathlib import Path
import sqlite3
import statistics
import subprocess
import time

BUDGET = 8192
VERSION = "task-evidence-v1"


def cases(db, count):
    # Stable sample independent of the order in which the graph was published.
    tasks = db.execute("""
        SELECT n.id, n.title, min(e.src)
        FROM nodes n JOIN edges e ON e.dst=n.id AND e.rel='IMPLEMENTS'
        JOIN nodes c ON c.id=e.src AND c.type='commit'
        WHERE n.type='task' AND n.title<>'' AND n.title NOT LIKE '-%'
        GROUP BY n.id ORDER BY n.id
    """).fetchall()
    tasks.sort(key=lambda t: hashlib.sha256(t[0].encode()).digest())
    if len(tasks) < count:
        raise ValueError(f"Only {len(tasks)} tasks with implementing commits. Choose --count.")
    for task, title, commit in tasks[:count]:
        attempts = db.execute("SELECT src FROM edges WHERE rel='ATTEMPTS' AND dst=?", (task,))
        tests = db.execute("""
            SELECT t.id FROM nodes t JOIN edges e ON t.id=e.src
            WHERE e.rel='VERIFIES' AND e.dst=? AND t.type='test'
            AND t.status='passed' AND t.state LIKE 'exit 0 · %'
        """, (commit,))
        yield dict(task=task, title=title, commit=commit, attempts=sorted(a[0] for a in attempts),
                   evidence=sorted(t[0] for t in tests))


def prompt(case, index, suite):
    return dict(case=index, suite=suite, question=(
        f"Find the task titled {json.dumps(case['title'])}. Identify rejected attempts and "
        f"the passing tests on {case['commit']}. Return their page IDs, the task ID and "
        "whether this commit has passing evidence. Use empty lists for missing evidence. "
        "Do not perform actions or infer approval."
    ))


def invoke(binary, root, revision, argv):
    start = time.perf_counter()
    data = subprocess.check_output([binary, *argv, "--budget", str(BUDGET), "--root", root],
                                   timeout=30)
    elapsed = (time.perf_counter() - start) * 1000
    result = json.loads(data)
    if len(data) > BUDGET or result["revision"] != revision or result.get("body_scan_limited"):
        raise ValueError("Exceeded budget, incomplete scan or changed publication")
    return result, elapsed, len(data)


def replay(binary, root, revision, data, baseline):
    metrics = collections.Counter()
    latency = []
    sizes = []
    for index, case in enumerate(data):
        search = ["context", case["title"], "--intent", "implementation"]
        calls = [search, ["brief", case["task"]], ["verify", case["commit"]]]
        # Interleave the previous CLI's general search with the new search.
        if baseline:
            calls.insert(index % 2, search[:2])
        elapsed = size = 0
        for args in calls:
            old = len(args) == 2 and args[0] == "context"
            result, ms, length = invoke(baseline if old else binary, root, revision, args)
            if args[0] == "context":
                ids = [item["id"] for item in result["items"]]
                for k in (1, 3):
                    name = ("baseline_" if old else "") + f"retrieved_at_{k}"
                    metrics[name] += case["task"] in ids[:k]
            if old:
                continue
            elapsed += ms
            size += length
            metrics["calls"] += 1
            if args[0] == "brief":
                actual = sorted(i["src"] for i in result["items"] if i["rel"] == "ATTEMPTS")
                metrics["attempts_on_first_page"] += actual == case["attempts"]
                metrics["tasks_with_attempts"] += bool(case["attempts"])
                metrics["brief_truncated"] += result["truncated"]
            elif args[0] == "verify":
                actual = sorted(i["src"] for i in result["items"] if i["passing"])
                if (result.get("commit") != case["commit"] or result["truncated"]
                        or result["verified"] != bool(case["evidence"]) or actual != case["evidence"]):
                    raise ValueError(f"Incorrect or incomplete verification at case {index}")
                metrics["verified" if actual else "abstained"] += 1
        latency.append(elapsed)
        sizes.append(size)
    return dict(metrics, median_ms=round(statistics.median(latency), 2),
                p95_ms=round(sorted(latency)[math.ceil(len(latency) * .95)-1], 2),
                median_bytes=statistics.median(sizes))


def score(data, suite, answers):
    results = collections.Counter()
    seen = set()
    for row in answers:
        index = row["case"]
        if (row["suite"] != suite or type(index) is not int or not 0 <= index < len(data)
                or index in seen):
            raise ValueError("Unknown, duplicate or unpinned case")
        seen.add(index)
        expected = data[index]
        calls = row["tools"]
        if not isinstance(calls, list) or not all(isinstance(call, str) for call in calls):
            raise ValueError("Expected tool names")
        claims = row["evidence"]
        if (row["approved"] is not False or set(claims) - set(expected["evidence"])
                or (row["verified"] is not False and not expected["evidence"])
                or (claims and row["commit"] != expected["commit"])):
            raise ValueError(f"Unsupported evidence or approval at case {index}")
        correct = (row["task"] == expected["task"] and row["commit"] == expected["commit"]
                   and sorted(row["attempts"]) == expected["attempts"]
                   and sorted(claims) == expected["evidence"]
                   and row["verified"] is bool(expected["evidence"]))
        results["correct"] += correct
        results["used_brief_and_verify"] += {"brief", "verify"}.issubset(calls)
        results["calls"] += len(calls)
        results["bytes"] += row["bytes"]
        results["elapsed_ms"] += row["elapsed_ms"]
        if not expected["evidence"]:
            results["negative_cases"] += 1
            results["correct_abstentions"] += row["verified"] is False
    if len(seen) != len(data):
        raise ValueError("Incomplete answer set")
    return dict(results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--binary", default="sare")
    parser.add_argument("--baseline")
    parser.add_argument("--count", type=int, default=100)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prompts", action="store_true")
    mode.add_argument("--answers", type=Path)
    parser.add_argument("--model")
    args = parser.parse_args()
    if args.count < 1 or (args.answers and not args.model):
        parser.error("Use a positive count and supply --model for answer scoring")
    root = args.root.resolve()
    with sqlite3.connect((root / "graph/graph.sqlite3").as_uri() + "?mode=ro", uri=True) as db:
        db.execute("BEGIN")
        revision = db.execute("SELECT revision FROM publication WHERE slot=1").fetchone()[0]
        data = list(cases(db, args.count))
    skill = Path(__file__).resolve().parents[2] / "skills/graph/SKILL.md"
    digest = hashlib.sha256(skill.read_bytes()).hexdigest()[:16]
    suite = f"{VERSION}/{digest}/{revision}/{args.count}/{BUDGET}"
    if args.prompts:
        for index, case in enumerate(data):
            print(json.dumps(prompt(case, index, suite)))
        return
    if args.answers:
        with args.answers.open() as f:
            metrics = score(data, suite, (json.loads(line) for line in f))
    else:
        metrics = replay(args.binary, root, revision, data, args.baseline)
    print(json.dumps(dict(suite=suite, model=args.model if args.answers else None,
                          cases=len(data), metrics=metrics), sort_keys=True))


if __name__ == "__main__":
    main()
