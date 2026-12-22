"""Run the actual journal migrations and SQL guards on an isolated SQLite database."""
import json
from pathlib import Path
import sqlite3
import unittest


ROOT = Path(__file__).resolve().parents[1]
MIGRATIONS = ROOT / "src-tauri/migrations"
SQL = (ROOT / "src-tauri/src/infrastructure/ai_agent_repository.rs").read_text(encoding="utf8")


def statement(prefix):
    start = SQL.index('"' + prefix) + 1
    return SQL[start:SQL.index('"', start)]


class JournalGuards(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        # Ubuntu 22.04's Python links SQLite 3.37. The only unixepoch() use here
        # is a timestamp default, irrelevant to the budget and ownership checks.
        if sqlite3.sqlite_version_info < (3, 38):
            self.db.create_function("unixepoch", 0, lambda: 1_800_000_000)
        self.db.executescript("""
            PRAGMA foreign_keys=ON;
            CREATE TABLE ai_chat_conversations(id TEXT PRIMARY KEY);
            CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, conversation_id TEXT, status TEXT);
            INSERT INTO ai_chat_conversations VALUES ('c');
            INSERT INTO ai_chat_messages VALUES ('a','c','streaming'),('u','c','completed');
        """)
        self.db.executescript((MIGRATIONS / "0034_ai_agent_checkpoints.sql").read_text(encoding="utf8"))
        self.db.executescript("""
            UPDATE ai_chat_messages SET agent_task_id='t' WHERE id='a';
            INSERT INTO ai_agent_runs(task_id,thread_id,assistant_id,user_id,options)
              VALUES ('t','c','a','u','{}');
            INSERT INTO ai_agent_checkpoints VALUES ('t','v1',NULL,'legacy');
        """)
        self.db.executescript((MIGRATIONS / "0045_ai_agent_jobs.sql").read_text(encoding="utf8"))

    def test_recovery_budget_and_late_claims(self):
        parameters = json.loads((ROOT / "agent-runtime/src/runtime-parameters.json").read_text(encoding="utf8"))
        query = statement("UPDATE ai_agent_runs SET attempts = attempts + 1")
        for maximum in [parameters["MAX_RECOVERIES"]["default"], 0, 1, 3]:
            self.db.execute("UPDATE ai_agent_runs SET attempts=1")
            for attempt in range(1, maximum + 2):
                args = ("t", "c", attempt, maximum, "t", False, "t", "t")
                row = self.db.execute(query, args).fetchone()
                self.assertEqual(row, (1,) if attempt <= maximum else None)
                self.assertIsNone(self.db.execute(query, args).fetchone())
            self.assertEqual(self.db.execute("SELECT attempts FROM ai_agent_runs").fetchone(), (1 + maximum,))

    def test_storage_accounting_rolls_back_without_losing_legacy_data(self):
        query = statement("UPDATE ai_agent_runs SET charged_bytes = charged_bytes + ?")
        for amount in (134217728, 0):
            self.db.execute("UPDATE ai_agent_runs SET charged_bytes=?", (amount,))
            self.db.commit()
            self.db.execute("INSERT INTO ai_agent_jobs(task_id,handle,parent_call,spec,state) VALUES ('t','h','p','{}','accepted')")
            changed = self.db.execute(query, (512, "t")).rowcount
            self.assertEqual(changed, 1)
            self.assertEqual(self.db.execute("SELECT used_bytes FROM ai_agent_storage_budget").fetchone(), (amount + 512,))
            self.db.rollback()
            self.assertIsNone(self.db.execute("SELECT * FROM ai_agent_jobs").fetchone())
            self.assertEqual(self.db.execute("SELECT used_bytes FROM ai_agent_storage_budget").fetchone(), (amount,))
            self.assertEqual(self.db.execute("SELECT data FROM ai_agent_checkpoints").fetchone(), ("legacy",))

    def test_ambiguous_effect_or_revocation_cannot_restart(self):
        query = statement("UPDATE ai_agent_runs SET attempts = attempts + 1")
        args = ("t", "c", 1, 3, "t", True, "t", "t")
        self.db.execute("UPDATE ai_chat_messages SET agent_task_id=NULL WHERE id='a'")
        self.assertIsNone(self.db.execute(query, args).fetchone())
        self.db.execute("UPDATE ai_chat_messages SET agent_task_id='t' WHERE id='a'")
        self.db.execute("DELETE FROM ai_agent_checkpoints")
        self.db.execute("INSERT INTO ai_agent_operations VALUES ('t','p','command','{}',NULL)")
        self.assertIsNone(self.db.execute(query, args).fetchone())
