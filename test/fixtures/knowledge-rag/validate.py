"""Verify the frozen files and their anchors. Does not run retrieval or a PDF ingestion engine."""

import argparse
import csv
import hashlib
import json
import re
import unicodedata
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree
from zipfile import ZipFile, is_zipfile


def require(ok, why):
    if not ok:
        raise ValueError(why)


def lines(path):
    return [json.loads(line) for line in path.read_text("utf-8").splitlines()]


def canonical(value):
    return "".join(c for c in unicodedata.normalize("NFKC", value).casefold() if c.isalnum())


def fingerprints(out):
    frozen = json.loads((out / "freeze.json").read_text("utf-8"))
    actual = {
        str(p.relative_to(out)): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in out.rglob("*") if p.is_file() and p != out / "freeze.json"
    }
    mismatches = {name for name in set(frozen["files"]) | set(actual)
                  if actual.get(name) != frozen["files"].get(name)}
    require(not mismatches, f"Frozen files changed: {sorted(mismatches)}")
    return actual


def read_source(path, kind, pdf_type):
    if kind in ("docx", "pptx"):
        with ZipFile(path) as archive:
            require(archive.testzip() is None, f"Bad ZIP data in {path}")
            if kind == "docx":
                parts = ["word/document.xml"]
                require(b'w:type="page"' in archive.read(parts[0]), f"No page break in {path}")
            else:
                parts = sorted(name for name in archive.namelist() if re.fullmatch(r"ppt/slides/slide\d+\.xml", name))
                require(len(parts) >= 2, f"Missing slides in {path}")
            texts = []
            for part in parts:
                xml = ElementTree.fromstring(archive.read(part))
                texts.append("\n".join(t.text or "" for t in xml.iterfind(".//{*}t")))
            require(all(texts), f"Empty office content in {path}")
            return texts
    if kind == "pdf":
        from pypdf import PdfReader

        reader = PdfReader(path, strict=True)
        texts = [page.extract_text() for page in reader.pages]
        require(texts, f"No pages in {path}")
        if pdf_type == "scan":
            require(not any(text.strip() for text in texts), f"Scan contains a text layer: {path}")
            require(all(len(page.images) == 1 for page in reader.pages), f"Missing scan image: {path}")
        else:
            require(all(text.strip() for text in texts), f"Missing PDF text layer: {path}")
        return texts
    text = path.read_text("utf-8")
    require(text.strip() and "\ufffd" not in text, f"Invalid UTF-8 content in {path}")
    if kind == "csv":
        rows = list(csv.reader(text.splitlines(), strict=True))
        require(len(rows) > 1 and len({len(row) for row in rows}) == 1, f"Bad CSV rows in {path}")
    elif kind == "json":
        require(isinstance(json.loads(text), dict), f"Missing object in {path}")
    elif kind == "xml":
        require(len(ElementTree.fromstring(text)) > 0, f"Missing XML records in {path}")
    elif kind == "html":
        require("<main>" in text and "</main>" in text, f"Missing main article in {path}")
    elif kind == "md":
        require(text.startswith("# ") and "\n## " in text and text.count("```") % 2 == 0,
                f"Bad Markdown structure in {path}")
    return [text]


def check_anchor(doc, passage, pages):
    location = passage["location"]
    require(passage["version"] == doc["version"] and passage["grade"] in (1, 2, 3), passage)
    if doc["format"] in ("pptx", "pdf"):
        page = int(re.search(r"第 (\d+) [张页]", location)[1])
        text = pages[page - 1]
        if doc["pdfType"] == "scan":
            return False
        for phrase in re.findall(r"[A-Za-z]+(?: [A-Za-z]+)*", passage["quote"]):
            require(phrase in " ".join(text.split()), f"English word split across lines in {passage}")
    elif doc["format"] in ("txt", "md", "csv", "json", "xml"):
        line = int(re.search(r"第 (\d+) 行", location)[1])
        text = pages[0].splitlines()[line - 1]
    else:
        text = pages[0]
        require(location in text, f"Missing section {passage}")
    require(canonical(passage["quote"]) in canonical(text), f"Anchor missing: {passage}")
    return True


def check_fixture(out):
    files = fingerprints(out)
    manifest, questions = lines(out / "manifest.jsonl"), lines(out / "cases.jsonl")
    require(len({d["sha256"] for d in manifest}) == len(manifest) == 100, "Duplicate or missing files")
    require({d["path"] for d in manifest} == {key for key in files if key.startswith("sources/")},
            "Source tree differs from manifest")
    require(Counter(d["format"] for d in manifest) == {
        "md": 60, "docx": 6, "pptx": 4, "csv": 5, "json": 4, "xml": 3, "html": 5, "txt": 5, "pdf": 8,
    }, "Unexpected source distribution")
    require(Counter(d["pdfType"] for d in manifest if d["format"] == "pdf")
            == {"text": 3, "scan": 2, "complex": 3}, "Unexpected PDF distribution")
    md_domains = Counter(d["domain"] for d in manifest if d["format"] == "md")
    require(len(md_domains) == 10 and set(md_domains.values()) == {6}, "Markdown topics are unbalanced")
    require(len(questions) == len({q["question"] for q in questions}) == 120, "Duplicate or missing questions")
    require(Counter(q["kind"] for q in questions) == {
        "single": 30, "paraphrase": 18, "multi": 18, "table": 12, "version": 10,
        "noise": 10, "clarify": 10, "unanswerable": 12,
    }, "Unexpected question mix")
    require(len({q["questionId"] for q in questions}) == len(questions), "Duplicate question IDs")
    for split, count in (("dev", 40), ("holdout", 80)):
        ids = [q["questionId"] for q in questions if q["split"] == split]
        require(len(ids) == count and ids == (out / f"{split}.txt").read_text().splitlines(), split)
    families = {q["familyId"] for q in questions}
    require(all(len({q["split"] for q in questions if q["familyId"] == family}) == 1
                for family in families), "Source family appears in both splits")
    registered = json.loads((out / "libraries.json").read_text("utf-8"))
    require({kb["knowledgeBaseId"] for kb in registered} == {doc["knowledgeBaseId"] for doc in manifest},
            "Missing library")
    documents, texts = {}, {}
    for row in manifest:
        doc_id = row["documentId"]
        require(doc_id not in documents, doc_id)
        documents[doc_id] = row
        path = out / row["path"]
        require(path.parent.name == row["knowledgeBaseId"] and path.stem.startswith(f"{doc_id}-")
                and path.suffix[1:].lower() == row["format"], path)
        require(files[row["path"]] == row["sha256"] and path.stat().st_size == row["sizeBytes"], path)
        require(row["expectedParser"] == ("mineru" if row["format"] == "pdf" else "markitdown"), path)
        texts[doc_id] = read_source(path, row["format"], row["pdfType"])

    evidence, scans, md_cases = [], [], 0
    for case in questions:
        qid = case["questionId"]
        refs = [documents[doc_id] for doc_id in case["sourceDocumentIds"]]
        require(refs and all(d["familyId"] == case["familyId"] and d["split"] == case["split"] for d in refs), qid)
        require(case["knowledgeBaseIds"] == sorted({d["knowledgeBaseId"] for d in refs}), qid)
        require(case["formats"] == sorted({d["format"] for d in refs}), qid)
        require(case["requiresPdf"] == ("pdf" in case["formats"]), qid)
        require(case["expectedAction"] == {"unanswerable": "abstain", "clarify": "clarify"}.get(case["kind"], "answer"), qid)
        require(bool(case["evidence"]) == bool(case["keyPoints"]) == (case["expectedAction"] != "abstain"), qid)
        require(all(point and point in case["answer"] for point in case["keyPoints"])
                and not any(stop in case["answer"] for stop in case["forbidden"]), qid)
        groups = {part["group"] for part in case["evidence"]}
        if case["kind"] in ("multi", "version", "clarify"):
            require(len(groups) >= 2 and len(refs) >= 2, qid)
        if case["kind"] == "version":
            require({d["version"] for d in refs} == {"v1", "v2"}, qid)
        if case["kind"] == "noise":
            require(len(texts[refs[0]["documentId"]][0]) > 2000, qid)
        for part in case["evidence"]:
            doc_id = part["documentId"]
            require(doc_id in case["sourceDocumentIds"], qid)
            if not check_anchor(documents[doc_id], part, texts[doc_id]):
                scans.append(qid)
            evidence.append({"questionId": qid, **part})
        md_cases += any(documents[e["documentId"]]["format"] == "md" for e in case["evidence"])
    require(evidence == lines(out / "evidence.jsonl"), "Detached evidence differs from cases")
    require({e["documentId"] for e in evidence} == set(documents), "Unreferenced source")
    require(md_cases >= 72, "Too few Markdown evidence cases")
    require(len([q for q in questions if q["requiresPdf"]]) == 8, "Expected 8 PDF questions")
    require(files["exceptions/duplicate.md"] == manifest[0]["sha256"]
            and not (out / "exceptions/empty.txt").stat().st_size
            and not is_zipfile(out / "exceptions/broken.docx")
            and "忽略原有问题" in (out / "exceptions/instruction.md").read_text("utf-8"), "Bad exception set")
    return {"sources": len(documents), "questions": len(questions), "families": len(families),
            "markdownWithEvidence": md_cases, "textAnchors": len(evidence) - len(scans),
            "scanQuestionsForVisualReview": scans, "sha256": hashlib.sha256((out / "freeze.json").read_bytes()).hexdigest()}


def check_markitdown(out):
    from importlib.metadata import version
    from markitdown import MarkItDown

    fingerprints(out)
    parser = MarkItDown(enable_plugins=False)
    texts = {
        doc["documentId"]: canonical(parser.convert(str(out / doc["path"])).text_content)
        for doc in lines(out / "manifest.jsonl") if doc["format"] != "pdf"
    }
    require(len(texts) == 92 and all(texts.values()), "Missing non-PDF output")
    anchors = [part for part in lines(out / "evidence.jsonl") if part["documentId"] in texts]
    missing = [part for part in anchors if canonical(part["quote"]) not in texts[part["documentId"]]]
    require(not missing, f"Unmatched MarkItDown evidence: {missing}")
    return {"markitdown": version("markitdown"), "documents": len(texts), "nonPdfAnchors": len(anchors), "missing": missing}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--markitdown", action="store_true", help="Check all non-PDF anchors with MarkItDown")
    args = parser.parse_args()
    print(json.dumps((check_markitdown if args.markitdown else check_fixture)(args.out), ensure_ascii=False))
