"""Hidden behavioral checks. Execute only inside the isolated grader process."""
import io
import json
import os
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch


def cli(package, *args):
    return subprocess.run([sys.executable, "-B", "-m", package, *map(str, args)],
                          capture_output=True, text=True, timeout=10)


def emit(path, text):
    path.write_text(text)
    return path


def layers(tmp):
    from dotenv import dotenv_layers
    a = emit(tmp / "base", "ROOT=base\nKEEP=x\nLOCAL=${ROOT}/here\n")
    b = emit(tmp / "upper", "KEEP=\nOUT=${ROOT}/out\n")
    orig = dict(os.environ)
    for stack in [[a, b], [b, a], [a]]:
        result = dotenv_layers(stack)
        expected = {"ROOT": "base", "LOCAL": "base/here", "KEEP": "" if stack[-1] == b else "x"}
        if b in stack:
            expected["OUT"] = "base/out" if stack[0] == a else "/out"
        assert result == expected, result
        args = ["-f", stack[0], "list", "--format", "json"]
        for layer in stack[1:]:
            args.extend(["--layer", layer])
        out = cli("dotenv", *args)
        assert out.returncode == 0 and json.loads(out.stdout) == expected, out
    assert os.environ == orig


def rename(tmp):
    from dotenv import rename_keys
    f = tmp / "rename"
    original = 'export A="B中文"\r\n# A,B\r\nB=2\r\nC=3'.encode()
    expected = original.replace(b'export A=', b'export B=').replace(b'\nB=2', b'\nA=2')
    for api in (True, False):
        f.write_bytes(original)
        if api:
            rename_keys(f, {"A": "B", "B": "A"})
        else:
            assert cli("dotenv", "-f", f, "rename", "A=B", "B=A").returncode == 0
        assert f.read_bytes() == expected
        f.write_bytes(original)
        if api:
            try:
                result = rename_keys(f, {"A": "B", "B": "C"})
            except Exception as error:
                result = error
            assert "C" in str(result)
        else:
            out = cli("dotenv", "-f", f, "rename", "A=B", "B=C")
            assert out.returncode and "C" in out.stdout + out.stderr
        assert f.read_bytes() == original


def lint(tmp):
    from dotenv import lint_dotenv
    p = tmp / "config"
    marker = "TEST_ONLY_marker27"
    for eol in ["\n", "\r\n"]:
        for lines, expected in [
            (['X="a', 'b"', '# note', 'X='+marker, "BAD='"],
             [{"kind": "duplicate", "line": 4}, {"kind": "syntax", "line": 5}]),
            (["# note", "A="+marker], []),
        ]:
            p.write_bytes(eol.join(lines).encode())
            assert lint_dotenv(p) == expected
            result = cli("dotenv", "-f", p, "lint")
            assert result.returncode == bool(expected) and json.loads(result.stdout) == expected
            assert marker not in result.stderr + result.stdout


def toc(tmp):
    import markdown
    text = '# 中文\n\n## Two *words* {#fixed}\n\n## Hello\n\n## Hello\n\n```\n# fake\n```\n'
    extensions = ["toc", "attr_list", "fenced_code"]
    for number, content in enumerate([text, ""]):
        for api in [True, False]:
            run = tmp / f"{number}-{api}"
            run.mkdir()
            src, html, output = emit(run/"input", content), run/"body", run/"tree"
            if api:
                calls = []
                original = markdown.Markdown.convert
                def counted(self, source):
                    calls.append(source)
                    return original(self, source)
                with patch.object(markdown.Markdown, "convert", counted):
                    markdown.markdownFromFile(input=str(src), output=str(html),
                                              extensions=extensions, toc_json=str(output))
                assert len(calls) == 1
            else:
                args = [arg for ext in extensions for arg in ("-x", ext)]
                result = cli("markdown", *args, "-f", html, "--toc-json", output, src)
                assert result.returncode == 0, result
            root = ET.fromstring("<doc>"+html.read_text()+"</doc>")
            headings = [(int(n.tag[1]), n.get("id"), "".join(n.itertext()))
                        for n in root.iter() if n.tag in ("h1","h2","h3")]
            tree = json.loads(output.read_text())
            def flatten(nodes):
                for node in nodes:
                    yield node["level"], node["id"], node["name"]
                    yield from flatten(node["children"])
            assert list(flatten(tree)) == headings
            if content:
                assert len(tree)==1 and len(tree[0]["children"])==3
                assert headings[1][1]=="fixed" and headings[2][1]!=headings[3][1]
            reference = markdown.markdown(content, extensions=extensions)
            assert html.read_text().strip() == reference.strip()


def heading(tmp):
    import markdown
    text = '# A {#fixed}\n\n### B\n\n###### C\n\n```\n# fake\n```'
    src, dest = emit(tmp/"input",text), tmp/"output"
    for with_toc in (True, False):
        exts = ["attr_list", "fenced_code"] + (["toc"] if with_toc else [])
        md = markdown.Markdown(extensions=exts, heading_start=3)
        body = md.convert(text)
        args = [arg for ext in exts for arg in ("-x", ext)]
        dest.write_text("old output")
        out = cli("markdown", *args, "--heading-start", "3", "-f", dest, src)
        assert out.returncode == 0
        for source in [body, dest.read_text()]:
            doc = ET.fromstring("<doc>"+source+"</doc>")
            assert [n.tag for n in doc.iter() if n.tag in ("h1","h2","h3","h4","h5","h6")] == ["h3","h5","h6"]
            assert doc.find(".//h3").get("id") == "fixed"
        if with_toc:
            levels = []
            def walk(nodes):
                for n in nodes:
                    levels.append(n["level"])
                    walk(n["children"])
            walk(md.toc_tokens)
            assert levels == [3,5,6]
    for bad in (0, 7, "bad"):
        dest.write_text("original")
        try:
            markdown.Markdown(heading_start=bad).convert(text)
        except (ValueError, TypeError):
            pass
        else:
            raise AssertionError("invalid library level accepted")
        out = cli("markdown", "--heading-start", bad, "-f", dest, src)
        assert out.returncode and dest.read_text()=="original"
    assert "<h1>" in markdown.markdown("# A")


def empty(tmp):
    from dotenv import get_key
    p = emit(tmp/"config", "EMPTY=\nBARE\nZERO=0\n")
    for k, v in [("ZERO","0"), ("BARE",None), ("ABSENT",None), ("EMPTY","")]:
        assert get_key(str(p),k) == v, k
        r=cli("dotenv","-f",p,"get",k)
        assert (r.returncode,r.stdout) == ((1,"") if v is None else (0,v+"\n")), k


def precedence(tmp):
    from dotenv import dotenv_values
    p = emit(tmp/"env", 'A=file\nOUT=${A}\nEMPTY=\nE=${EMPTY:-x}\nM=${MISSING:-x}\n')
    for override, expected in [(False,"os"),(True,"file")]:
        code = ("import os,sys;from dotenv import load_dotenv;load_dotenv(sys.argv[1],override="+str(override)+");"
                "assert (os.environ['OUT'],os.environ['E'],os.environ['M'])==("+repr(expected)+",'','x')")
        subprocess.run([sys.executable,"-c",code,str(p)],env={**os.environ,"A":"os"},check=True)
    assert dotenv_values(p,interpolate=False)["OUT"] == "${A}"


def anchors(tmp):
    import markdown
    for reverse in (False, True):
        titles = ["# Label {#hello}","## Hello","### Hello","## 中文"]
        if reverse: titles[:2] = titles[1::-1]
        md = markdown.Markdown(extensions=["attr_list","toc"])
        doc = ET.fromstring("<doc>"+md.convert("\n\n".join(titles))+"</doc>")
        toc = ET.fromstring(md.toc)
        headers = list(doc)
        ids = [n.attrib["id"] for n in headers]
        assert len(set(ids))==4 and next(n for n in headers if n.text=="Label").attrib["id"]=="hello"
        assert [(a.get("href"),a.text) for a in toc.iter("a")] == [("#"+n.attrib["id"],n.text) for n in headers]


def reset(tmp):
    import markdown
    def create():
        return markdown.Markdown(extensions=["meta","toc"])
    def state(md, s):
        html = md.convert(s)
        return (html,md.Meta,md.toc,md.toc_tokens)
    md=create()
    alt=create()
    state(alt,"Author: Z\n\n# Z")
    for s in ["Author: A\n\n# A","","Author: C\n\n# C"]:
        md.reset().reset()
        assert state(md,s) == state(create(),s)
        assert alt.Meta == {"author":["Z"]}


def footnotes(tmp):
    import markdown
    for first, second, definitions in [
        ("Title[^a]", "again[^a] and b[^b] and a[^a]", "[^a]: A\n[^b]: B"),
        ("Title", "one[^a]", "[^a]: A"), ("Title", "text", "")]:
        md=markdown.Markdown(extensions=["toc","footnotes"])
        html=md.convert(f"# {first}\n\n{second}\n\n{definitions}").replace("&nbsp;","&#160;").replace("&", "&amp;").replace("&amp;#","&#")
        root=ET.fromstring("<doc>"+html+"</doc>")
        ids=[n.get("id") for n in root.iter("sup")]
        assert len(ids)==len(set(ids))
        links=[a.get("href")[1:] for a in root.iter("a") if a.get("class")=="footnote-backref"]
        assert sorted(links)==sorted(ids)
        for note in root.iter("li"):
            for link in note.iter("a"):
                if link.get("class") == "footnote-backref":
                    reference = next(ref for ref in root.iter("sup") if "#"+ref.attrib["id"] == link.attrib["href"])
                    assert reference.find("a").attrib["href"] == "#"+note.attrib["id"]
        assert md.toc_tokens[0]["name"]=="Title"


CASES = [layers,rename,lint,toc,heading,empty,precedence,anchors,reset,footnotes]

if __name__ == "__main__":
    number = int(sys.argv[1])
    module = __import__("dotenv" if number in (1,2,3,6,7) else "markdown")
    assert Path(module.__file__).resolve().is_relative_to(Path("/project"))
    with tempfile.TemporaryDirectory() as tmp:
        CASES[number-1](Path(tmp))
