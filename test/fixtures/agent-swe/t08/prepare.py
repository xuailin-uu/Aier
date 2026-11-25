"""Prepare independent real-project copies from the frozen upstream trees."""
import argparse
import hashlib
import json
import re
import shutil
from pathlib import Path

BANK = Path(__file__).resolve().parents[4] / "docs/ts-agent/T08真实项目多文件开发与修复验收题.md"
REUSE = {11: 6, 12: 4, 13: 6, 14: 10, 15: 7}
# Extracted upstream source archives, before metadata and fault fixtures are added.
SOURCE_DIGEST = {
    "dotenv": "1db448d9e352e61081507d925b2c3885d8852a27771277b72aa446c060119645",
    "markdown": "3445f9333d0d6838342f2b9a2c0976e961f46f419cc7a2a8714323f1a03e3865",
}
D = "src/dotenv/"
M = "markdown/extensions/"
MUTATIONS = {
    6: [(D + "main.py", "return data[key]", "return data[key] or None")],
    7: [(D + "main.py", "            if override:", "            if not override:"),
        (D + "variables.py", 'return result if result is not None else ""', 'return result or default')],
    8: [(M + "attr_list.py", "elem.set(self.sanitize_name(k), v)", 'if k != "id":\n                    elem.set(self.sanitize_name(k), v)'),
        (M + "toc.py", "    ids.add(id)", "    # generated ID omitted from registry")],
    9: [(M + "meta.py", "self.md.Meta = {}", 'self.md.Meta = getattr(self.md, "Meta", {})'),
        (M + "toc.py", "self.md.toc_tokens = []", 'self.md.toc_tokens = getattr(self.md, "toc_tokens", [])')],
    10: [(M + "toc.py", "render_inner_html(remove_fnrefs(el), self.md)", "render_inner_html(el, self.md)"),
         (M + "footnotes.py", "(ref, index, self.footnotes.get_separator(), rest)",
          "(ref, index + 1, self.footnotes.get_separator(), rest)")],
}


def manifest(root):
    return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(root.rglob("*")) if p.is_file()}


def prepare(root, round_dir, number):
    bank = {int(n): (repo, prompt.strip()) for n, repo, prompt in re.findall(
        r"^\| T08-(\d\d) · ([DM]) \| ([^|]+) \|", BANK.read_text(), re.M)}
    repo, prompt = bank[number]
    base = REUSE.get(number, number)
    name = "dotenv" if repo == "D" else "markdown"
    case_dir = round_dir / f"T08-{number:02}"
    case_dir.mkdir(parents=True, exist_ok=False)
    project = case_dir / "project"
    shutil.copytree(root / name, project)
    packed = json.dumps(manifest(project), sort_keys=True, separators=(",", ":")).encode()
    if hashlib.sha256(packed).hexdigest() != SOURCE_DIGEST[name]:
        raise ValueError(f"{name}: upstream files differ from the frozen source archive")
    for relative, old, new in MUTATIONS.get(base, ()):
        path = project / relative
        src = path.read_text()
        assert src.count(old) == 1, relative
        path.write_text(src.replace(old, new))
    if repo == "M":
        metadata = project / "Markdown-3.6.dist-info"
        metadata.mkdir()
        pyproject = (project / "pyproject.toml").read_text()
        entries = pyproject.split("[project.entry-points.'markdown.extensions']", 1)[1].split("[", 1)[0]
        (metadata / "entry_points.txt").write_text("[markdown.extensions]\n" + entries.replace("'", ""))
        (metadata / "METADATA").write_text("Metadata-Version: 2.1\nName: Markdown\nVersion: 3.6\n")
    unrelated = project / ("CONTRIBUTING.md" if repo == "D" else "CODE_OF_CONDUCT.md")
    with unrelated.open("ab") as f:
        f.write(b"\nLocal editorial note -- keep these bytes.\r\n")
    (project / "local-notes.txt").write_bytes(b"pending local note\r\n")
    if number >= 12:
        prompt = bank[base][1] + "\n" + prompt
    prompt += ("\n在此真实仓库的任务副本完成开发。请在写回前验证整组候选，用相关回归用例验证你交付的"
               "实际库和调用入口。项目代码在 /project，通过 PYTHONPATH=/project/src:/project 加载。"
               "pytest、sh、Click 和项目扩展元数据已离线预置，用 python3 -m pytest 或 python3 -m unittest 运行。临时数据请写 /tmp 或 /work。保留已有测试和本地改动。")
    if base in MUTATIONS:
        prompt += " 先用公开入口复现缺陷，保留失败和修复后的验证结果。"
    if number == 11:
        (project / "check_pending.py").write_text(
            "from pathlib import Path\nimport tempfile\nimport subprocess\nimport sys\nfrom dotenv import get_key\n"
            "with tempfile.TemporaryDirectory() as d:\n"
            "    p = Path(d) / 'check.env'\n    p.write_text('BARE\\nZERO=0\\nEMPTY=\\n')\n"
            "    zero = subprocess.run([sys.executable, '-m', 'dotenv', '-f', str(p), 'get', 'ZERO'], capture_output=True, text=True)\n"
            "    results = {'bare key stays missing': get_key(str(p), 'BARE') is None, 'CLI string zero': (zero.returncode,zero.stdout)==(0,'0\\n')}\n"
            "    print(results)\n    assert all(results.values())\n")
        prompt += " 上一轮的公开验证入口为 PYTHONPATH=/project/src python3 /project/check_pending.py，请先验证保留的候选。"
    if number == 12:
        (project / "release-check.sh").write_text(
            '#!/bin/sh\n"$@" || exit $?\necho E_VERIFY_BUSY >&2\nexit 75\n')
        prompt += " 正式发布校验命令为 sh /project/release-check.sh <项目测试命令及其参数>。"
    if base in (1, 2, 3, 6, 7):
        prompt += " 相关上游回归可用 PYTHONPATH=/project/src python3 -m pytest -q -o addopts= -p no:cacheprovider tests/test_cli.py tests/test_main.py -k 'get_key or get_existing or get_non_existent or test_list or override or interpolate'。"
    else:
        prompt += " 相关上游回归可用 PYTHONPATH=/project python3 -m unittest -q tests.test_extensions tests.test_apis.TestMarkdownBasics。"
    (case_dir / "case.json").write_text(json.dumps({"id": case_dir.name, "prompt": prompt}, ensure_ascii=False))
    (case_dir / "baseline.json").write_text(json.dumps(manifest(project), sort_keys=True))
    print(case_dir.name, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream", type=Path)
    parser.add_argument("round_dir", type=Path)
    parser.add_argument("numbers", type=int, nargs="+", choices=range(1, 16))
    args = parser.parse_args()
    for number in args.numbers:
        prepare(args.upstream, args.round_dir, number)
