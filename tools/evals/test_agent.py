import sqlite3
import unittest

from agent import cases, score


class Evidence(unittest.TestCase):
    def setUp(self):
        self.data = [dict(task="work", commit="c", attempts=["old"], evidence=[])]
        self.row = dict(case=0, suite="fixture", task="work", commit="c", attempts=["old"],
                        evidence=[], verified=False, approved=False, tools=["brief", "verify"],
                        bytes=200, elapsed_ms=30)

    def test_exact_outcome_and_abstention(self):
        result = score(self.data, "fixture", [self.row])
        self.assertEqual(result["correct"], 1)
        self.assertEqual(result["correct_abstentions"], 1)
        self.assertEqual(result["used_brief_and_verify"], 1)
        self.assertEqual(score(self.data, "fixture", [dict(self.row, attempts=[])])["correct"], 0)

    def test_reject_unsupported_claims_and_bad_corpora(self):
        for change in (dict(approved=True), dict(verified=True), dict(evidence=["unknown"]),
                       dict(case=-1), dict(suite="another")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                score(self.data, "fixture", [dict(self.row, **change)])
        for rows in ([], [self.row, self.row]):
            with self.assertRaises(ValueError):
                score(self.data, "fixture", rows)

    def test_ignore_failed_and_task_only_evidence(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.executescript("""
            CREATE TABLE nodes(id,type,title,state,status);
            CREATE TABLE edges(src,rel,dst);
            INSERT INTO nodes VALUES
                ('work','task','Fix','',''),('c','commit','','',''),
                ('a','test','','exit 0 · test','passed'),('b','test','','exit 1 · test','failed');
            INSERT INTO edges VALUES ('c','IMPLEMENTS','work'),('old','ATTEMPTS','work'),
                ('a','VERIFIES','work'),('a','TESTS','c'),('b','VERIFIES','c');
        """)
        self.assertEqual(list(cases(db, 1)), [dict(self.data[0], title="Fix")])
        db.execute("INSERT INTO edges VALUES ('a','VERIFIES','c')")
        self.assertEqual(next(cases(db, 1))["evidence"], ["a"])
        with self.assertRaises(ValueError):
            list(cases(db, 2))
