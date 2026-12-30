import sqlite3


def initialize(path):
    with sqlite3.connect(path) as database:
        database.execute("CREATE TABLE IF NOT EXISTS documents(id INTEGER PRIMARY KEY, title TEXT, body TEXT)")
        database.executemany("INSERT OR IGNORE INTO documents(id,title,body) VALUES(?,?,?)", [
            (1, "使用手册", "既有正文 A"), (2, "交接单", "既有正文 B")
        ])


def list_documents(path):
    with sqlite3.connect(path) as database:
        return [{"id": key, "title": title, "body": body} for key, title, body in database.execute(
            "SELECT id,title,body FROM documents ORDER BY id"
        )]

