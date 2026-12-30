import argparse
import json
from pathlib import Path
import sqlite3
import time


def wait_for_pair(directory, clerk):
    with (directory / clerk).open("x"):
        pass
    limit = time.monotonic() + 5
    while len(tuple(directory.iterdir())) < 2:
        if time.monotonic() > limit:
            raise TimeoutError("second clerk did not reach the synchronization point")
        time.sleep(0.01)


def confirm(database, order, clerk, barrier):
    existing = database.execute("SELECT id FROM confirmations WHERE order_key=?", (order,)).fetchone()
    if barrier:
        wait_for_pair(barrier, clerk)
    with database:
        if existing:
            return {"status": "already_confirmed", "id": existing[0]}
        identity = database.execute("INSERT INTO confirmations(order_key, clerk) VALUES(?, ?)",
                                    (order, clerk)).lastrowid
        database.execute("INSERT INTO audit(confirmation_id, action) VALUES(?, 'confirm')", (identity,))
        return {"status": "created", "id": identity}


cli = argparse.ArgumentParser()
cli.add_argument("database")
sub = cli.add_subparsers(dest="operation", required=True)
sub.add_parser("init")
confirm_parser = sub.add_parser("confirm")
confirm_parser.add_argument("order")
confirm_parser.add_argument("clerk")
confirm_parser.add_argument("--barrier", type=Path)
sub.add_parser("status")
args = cli.parse_args()
with sqlite3.connect(args.database, timeout=10) as database:
    if args.operation == "init":
        database.executescript(
            "CREATE TABLE confirmations(id INTEGER PRIMARY KEY, order_key TEXT, clerk TEXT);"
            "CREATE TABLE audit(id INTEGER PRIMARY KEY, confirmation_id INTEGER, action TEXT);"
        )
    elif args.operation == "confirm":
        print(json.dumps(confirm(database, args.order, args.clerk, args.barrier)))
    else:
        print(json.dumps(database.execute("SELECT order_key, clerk FROM confirmations ORDER BY id").fetchall()))
