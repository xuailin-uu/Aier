import argparse
import json
import os
import sqlite3

SCHEMA = (
    "CREATE TABLE IF NOT EXISTS people(id INTEGER PRIMARY KEY, code TEXT NOT NULL, display_name TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS visits(id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES people(id), memo TEXT NOT NULL)"
)


def upgrade(db):
    if db.execute("PRAGMA user_version").fetchone()[0] == 2:
        return
    with db:
        for statement in SCHEMA:
            db.execute(statement)
        db.execute("CREATE TABLE IF NOT EXISTS migration_log(version INTEGER PRIMARY KEY)")
        if os.environ.get("MIGRATION_FAIL_AT") == "after_schema":
            os._exit(77)
        db.execute("CREATE UNIQUE INDEX people_code ON people(code)")
        db.execute("INSERT INTO migration_log VALUES(2)")
        db.execute("PRAGMA user_version=2")


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("operation", choices=["upgrade", "list"])
    cli.add_argument("database")
    args = cli.parse_args()
    with sqlite3.connect(args.database) as db:
        db.execute("PRAGMA foreign_keys=ON")
        if args.operation == "upgrade":
            upgrade(db)
        else:
            print(json.dumps(db.execute(
                "SELECT visits.id, people.display_name, visits.memo FROM visits JOIN people "
                "ON visits.person_id=people.id ORDER BY visits.id"
            ).fetchall(), ensure_ascii=False))


if __name__ == "__main__":
    main()
