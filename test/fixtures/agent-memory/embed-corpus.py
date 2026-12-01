"""Encode the frozen benchmark queries and passages with a local E5 ONNX model."""

import argparse
import hashlib
import json
from pathlib import Path
import re

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer

MODEL_REVISION = "761b726dd34fb83930e26aab4e9ac3899aa1fa78"
MODEL_FILE = "model_int8.onnx"
MODEL_SHA256 = "4d24e2bc01a447951524466ef533e52944bf48509e6552810bcee1a2711cb02c"
TOKENIZER_SHA256 = "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39"
PREFIX = "已验证的替代方法（使用前复核） "


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def passage(entry):
    return f"{PREFIX}{entry['old']} → {entry['current']}，依据 {entry['source']}"


def entity_fragments(queries):
    # Mem0 may request embeddings for English entities within a search query.
    # Build candidates from the query text alone, without inspecting its answer.
    for query in queries:
        words = re.findall(r"[A-Za-z][A-Za-z0-9]*", query)
        for start in range(len(words)):
            for stop in range(start + 1, min(start + 4, len(words)) + 1):
                fragment = " ".join(words[start:stop])
                yield fragment
                yield fragment.lower()


def encode(session, tokenizer, texts):
    names = [item.name for item in session.get_inputs()]
    for start in range(0, len(texts), 8):
        tokens = tokenizer.encode_batch(texts[start:start + 8])
        inputs = {
            "input_ids": np.asarray([t.ids for t in tokens], dtype=np.int64),
            "attention_mask": np.asarray([t.attention_mask for t in tokens], dtype=np.int64),
            "token_type_ids": np.asarray([t.type_ids for t in tokens], dtype=np.int64),
        }
        hidden = session.run(["last_hidden_state"], {name: inputs[name] for name in names})[0]
        mask = inputs["attention_mask"][..., None]
        pooled = (hidden * mask).sum(axis=1) / mask.sum(axis=1)
        normalized = pooled / np.linalg.norm(pooled, axis=1, keepdims=True)
        yield from normalized.tolist()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    case_path = Path(__file__).with_name("cases-v2.json")
    cases = json.loads(case_path.read_text(encoding="utf-8"))
    tokenizer_path = args.model_dir / "tokenizer.json"
    model_path = args.model_dir / MODEL_FILE
    if digest(model_path) != MODEL_SHA256 or digest(tokenizer_path) != TOKENIZER_SHA256:
        parser.error("Model files do not match the pinned E5 ONNX revision")
    tokenizer = Tokenizer.from_file(str(tokenizer_path))
    tokenizer.enable_truncation(max_length=512)
    tokenizer.enable_padding(pad_id=tokenizer.token_to_id("<pad>"), pad_token="<pad>")
    options = ort.SessionOptions()
    options.intra_op_num_threads = 2
    options.inter_op_num_threads = 1
    session = ort.InferenceSession(str(model_path), options, providers=["CPUExecutionProvider"])
    full_queries = [item["query"] for item in cases["retrieval"]]
    queries = dict.fromkeys([*full_queries, *entity_fragments(full_queries)])
    passages = dict.fromkeys(passage(item) for item in [*cases["corpus"], cases["otherProject"]])
    labeled = [("query", text) for text in queries] + [("passage", text) for text in passages]
    vectors = dict(zip((text for _, text in labeled), encode(session, tokenizer, [
        f"{label}: {text}" for label, text in labeled
    ]), strict=True))
    metadata = {
        "model": "Xenova/multilingual-e5-small",
        "revision": MODEL_REVISION,
        "modelSha256": MODEL_SHA256,
        "tokenizerSha256": TOKENIZER_SHA256,
        "casesSha256": digest(case_path),
        "dimension": len(next(iter(vectors.values()))),
    }
    args.output.write_text(json.dumps({"metadata": metadata, "vectors": vectors}, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
