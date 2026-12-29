"""Cross-check a published stage report against its evidence with offline Chromium."""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

from playwright.sync_api import sync_playwright


def check_rows(root):
    html = (root / "report.html").read_text(encoding="utf-8")
    payload = html.split('id="evidence">', 1)[1].split("</script>", 1)[0]
    report = json.loads(payload)
    rows = {r["id"]: r for r in report["runs"]}
    assert len(rows) == len(report["runs"])
    stages = [folder for folder in sorted(root.glob("s[0-6]")) if (folder / "scores.jsonl").is_file()]
    assert [s["id"] for s in report["stages"]] == [p.name for p in stages]
    totals = {}
    for stage, folder in zip(report["stages"], stages):
        raw = (folder / "scores.jsonl").read_bytes()
        assert stage["digest"] == sha256(raw).hexdigest()
        observed = Counter()
        for line in raw.splitlines():
            scored = json.loads(line)
            job = scored["job"]
            observed[job["jobId"].split(".")[0]+"."+job["path"]] += 1
            row = rows.pop(job["jobId"])
            assert row["stage"] == stage["id"] and row["path"] == job["path"]
            assert report["cases"][row["q"]] == scored["case"]
            assert row["questions"] == (scored["result"].get("questionPanel") or {}).get("questions", [])
            assert row["answer"] == (scored["result"].get("answer") or "")
            assert all(row["m"].get(k) == v for k, v in scored["metrics"].items())
            assert len(row["calls"]) == len(scored.get("calls", []))
            assert [report["texts"][h["text"]] for h in row["hits"]] == [h["text"] for h in scored["ranks"]]
        if "counts" in stage["manifest"]:
            assert observed == stage["manifest"]["counts"]
        if "extra" in stage:
            extra = [json.loads(line) for line in (folder / "extra.jsonl").read_text().splitlines()]
            assert extra == stage["extra"] and len(extra)==40
            assert sum(r["passed"] for r in extra) == sum(
                all(w in text for w in case["required"]) and not any(w in text for w in case["forbidden"])
                for row in map(json.loads, (folder / "extra-raw.jsonl").read_text().splitlines())
                for case in report["extraCases"] if case["questionId"]==row["job"]["questionId"]
                for text in ["\n".join(h["text"] for h in row["result"]["receipt"]["hits"] if "citation" in h)]
            )
        totals[stage["id"]] = dict(observed)
    assert not rows
    return report, totals


def check_page(page, root, report, inspection):
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("request", lambda r: errors.append(r.url) if not r.url.startswith("file:") else None)
    page.set_default_timeout(5000)
    page.goto((root / "report.html").as_uri())
    page.wait_for_selector("#cards strong")
    assert not errors, errors
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert page.locator("#cards .stat").count() == 4
    if inspection:
        page.screenshot(path=str(inspection / "overview.png"))
    for stage in report["stages"]:
        page.select_option("#phase", value=stage["id"])
        expected = [r for r in report["runs"] if r["stage"] == stage["id"] and r["group"] == "选定库"
                    and r["path"] == "chat" and report["cases"][r["q"]]["split"] == "holdout"]
        numerator = sum(r["m"]["endToEnd"] for r in expected)
        assert page.locator("#cards strong small").nth(2).inner_text() == f"{numerator} / {len(expected)}"
        for path, key in (("chat", "endToEnd"), ("retrieval", "completeEvidence@sent")):
            paired = page.locator(f'#paired [data-path="{path}"][data-ref="s0"]')
            if stage["id"] == "s0" or not paired.count():
                continue
            def results(s):
                return {r["q"]: int(r["m"].get(key, 1-r["m"].get("falseRetrieval", 1)))
                        if r["m"]["success"] else 0 for r in report["runs"]
                        if r["stage"] == s and r["group"] == "选定库" and r["path"] == path
                        and report["cases"][r["q"]]["split"] == "holdout"}
            before, after = results("s0"), results(stage["id"])
            deltas = Counter(after[q]-before[q] for q in before.keys() & after.keys())
            pills = paired.locator("..").locator(".pill").all_text_contents()
            assert pills[:3] == [f"改善 {deltas[1]}", f"退化 {deltas[-1]}", f"持平 {deltas[0]}"]
    if report["extraCases"]:
        assert page.locator("#supplement tbody tr").count() == len(report["extraCases"])
    if report["revision"]:
        assert page.locator("#update tbody tr").count() == 5
    for key, section, row_count in [("parent","windows",2),("focus","focused",4),("scale","scale",3)]:
        if report["supplement"].get(key):
            assert page.locator("#"+section+" tbody tr").count() == row_count
    if inspection and report["extraCases"]:
        original_size = page.viewport_size
        section = page.locator("#additional")
        page.set_viewport_size(dict(width=original_size["width"], height=section.evaluate("e => Math.ceil(e.scrollHeight + document.querySelector('header').offsetHeight + 100)")))
        page.click('a[href="#additional"]')
        page.wait_for_function("() => document.querySelector('#additional').getBoundingClientRect().top < 220")
        page.screenshot(path=str(inspection/"supplement.png"))
        page.set_viewport_size(original_size)
    page.select_option("#split", value="all")
    page.select_option("#path", value="retrieval")
    assert "112 题" in page.locator("#paging").inner_text()
    assert page.locator("#paging button").first.is_disabled()
    page.click("#paging [data-page='1']")
    assert page.locator("#paging button").first.is_enabled()
    page.select_option("#group", value="全部库")
    assert "24 题" in page.locator("#paging").inner_text()
    page.select_option("#group", value="重排")
    assert "8 题" in page.locator("#paging").inner_text()
    page.select_option("#split", value="dev")
    assert page.locator("#save").is_disabled()
    page.click("#reset")
    page.select_option("#path", value="chat")
    sample = next(r for r in expected if r["hits"])
    page.fill("#search", sample["q"])
    page.click("#questions [data-id='0']")
    assert sample["q"] in page.locator("#dialog-title").inner_text()
    assert page.locator("#details .panel").last.locator(".sources summary").count() == len(sample["hits"])
    page.locator("#details .panel").last.locator(".sources summary").first.click()
    displayed = page.locator("#details .panel").last.locator(".sources details[open] .pre").text_content()
    assert displayed in {report["texts"][hit["text"]] for hit in sample["hits"]}
    if inspection:
        page.screenshot(path=str(inspection / "evidence.png"))
    page.keyboard.press("Escape")
    with page.expect_download() as dl:
        page.click("#save")
    exported = json.loads(dl.value.path().read_text(encoding="utf-8"))
    assert any(r["after"]["id"] == sample["id"] for r in exported)
    page.emulate_media(color_scheme="dark")
    page.wait_for_selector('html[data-theme="dark"]')
    page.select_option("#theme", value="light")
    page.wait_for_selector('html[data-theme="light"]')
    page.select_option("#theme", value="dark")
    page.click("a[href='#quality']")
    if inspection:
        page.screenshot(path=str(inspection / "quality-dark.png"))
    assert not errors, errors


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--inspection", type=Path)
    args = parser.parse_args()
    if args.inspection:
        args.inspection.mkdir(exist_ok=True, parents=True)
    root = args.root.resolve()
    report, counts = check_rows(root)
    with sync_playwright() as pw:
        browser = pw.chromium.launch(headless=True, args=["--disable-gpu"])
        try:
            page = browser.new_page(viewport={"width": 1440, "height": 1000}, offline=True,
                                    locale="zh-CN", color_scheme="light")
            check_page(page, root, report, args.inspection)
        finally:
            browser.close()
    print(json.dumps({"offline": True, "checked": counts}, ensure_ascii=False))
