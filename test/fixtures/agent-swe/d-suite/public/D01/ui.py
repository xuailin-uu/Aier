from html import escape


def page(active):
    return "<!doctype html><title>资料</title><h1>资料</h1><ul>" + "".join(
        f'<li>{escape(document["title"])}</li>' for document in active
    ) + "</ul>"
