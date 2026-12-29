"""Loopback-only ONNX inference for the isolated desktop knowledge benchmark."""
import argparse
import hashlib
import json
import errno
import threading
from socketserver import ThreadingMixIn
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer


class Encoder:
    def __init__(self, root: Path, name: str, threads: int):
        self.tokenizer = Tokenizer.from_file(str(root / f"{name}.json"))
        self.tokenizer.no_truncation()
        self.tokenizer.no_padding()
        self.pad = self.tokenizer.token_to_id("<pad>") or 0
        options = ort.SessionOptions()
        options.intra_op_num_threads = threads
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")
        self.session = ort.InferenceSession(
            str(root / f"{name}.onnx"), options, providers=["CPUExecutionProvider"]
        )
        self.inputs = [item.name for item in self.session.get_inputs()]
        self.lock = threading.Lock()

    def infer(self, texts, query=None):
        # The tokenizer mutates its window configuration. A long cross-encoder
        # call must not block the unrelated query encoder or corrupt its state.
        with self.lock:
            return self._infer(texts, query)

    def _infer(self, texts, query=None):
        # Score long inputs in overlapping windows. No suffix disappears at token 512.
        pairs = query is not None
        self.tokenizer.enable_truncation(
            max_length=512, stride=0 if pairs else 32, strategy="only_second" if pairs else "longest_first"
        )
        encoded = self.tokenizer.encode_batch([(query, t) for t in texts] if pairs else texts)
        windows = [(i, w) for i, e in enumerate(encoded) for w in [e, *e.overflowing]]
        grouped = [[] for _ in texts]
        windows.sort(key=lambda pair: len(pair[1].ids))
        for start in range(0, len(windows), 8):
            batch = windows[start:start + 8]
            shape = (len(batch), len(batch[-1][1].ids))
            data = {name: np.zeros(shape, dtype=np.int64) for name in self.inputs}
            data["input_ids"].fill(self.pad)
            for n, (_, encoding) in enumerate(batch):
                length = len(encoding.ids)
                data["input_ids"][n, :length] = encoding.ids
                data["attention_mask"][n, :length] = 1
                if "token_type_ids" in data:
                    data["token_type_ids"][n, :length] = encoding.type_ids
            output = self.session.run(None, data)[0]
            for (index, _), row in zip(batch, output, strict=True):
                grouped[index].append(row[0].copy())
        if pairs:
            return [float(max(group)) for group in grouped], len(windows)
        vectors = np.stack([np.mean(group, axis=0) for group in grouped])
        vectors /= np.linalg.norm(vectors, axis=1, keepdims=True)
        assert np.isfinite(vectors).all() and vectors.shape == (len(texts), 512)
        return vectors.tolist(), len(windows)


class ModelServer(ThreadingMixIn, HTTPServer):
    def __init__(self, address, width):
        self.request_queue_size = 2 * width
        self.admission = threading.BoundedSemaphore(width)
        super().__init__(address, Handler)

    def process_request(self, request, client_address):
        self.admission.acquire()
        try:
            request.settimeout(120)
            super().process_request(request, client_address)
        except BaseException:
            self.admission.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.admission.release()


log_lock = threading.Lock()


class Handler(BaseHTTPRequestHandler):
    def reply(self, code, value):
        data = json.dumps(value, allow_nan=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.reply(200, {"models": list(models)})

    def do_POST(self):
        start = time.perf_counter()
        log = {"path": self.path, "at": time.time()}
        try:
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            model = request["model"]
            log["model"] = model
            if self.path == "/v1/embeddings" and model == "bge-small-zh-v1.5":
                texts = request["input"]
                if isinstance(texts, str):
                    texts = [texts]
                embeddings, count = models[model].infer(texts)
                response = {"data": [{"index": i, "embedding": e} for i, e in enumerate(embeddings)]}
            elif self.path == "/v1/rerank" and model == "bge-reranker-base":
                texts = request["documents"]
                scores, count = models[model].infer(texts, request["query"])
                order = sorted(range(len(scores)), key=scores.__getitem__, reverse=True)
                response = {"results": [{"index": i, "relevance_score": scores[i]}
                                        for i in order[:request.get("top_n")]]}
                log["topN"] = request.get("top_n")
            else:
                raise ValueError("unexpected model or endpoint")
            log.update(inputs=len(texts), windows=count, ok=True,
                       digest=hashlib.sha256(json.dumps(texts, ensure_ascii=False).encode()).hexdigest())
            self.reply(200, response)
        except Exception as error:
            log.update(ok=False, reason=type(error).__name__)
            self.reply(422, {"error": str(error)})
        finally:
            log["elapsedMs"] = round((time.perf_counter() - start) * 1000, 2)
            with log_lock, args.log.open("a", encoding="utf8") as sink:
                print(json.dumps(log), file=sink)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("--threads", type=int, default=5)
    parser.add_argument("--port", type=int, default=18082)
    parser.add_argument("--clients", type=int, default=1)
    parser.add_argument("--await-handoff", action="store_true")
    args = parser.parse_args()
    if args.clients < 1:
        parser.error("Client concurrency must be positive")
    models = {f"bge-{name}": Encoder(args.root, name, args.threads)
              for name in ["small-zh-v1.5", "reranker-base"]}
    print("models loaded", flush=True)
    until = time.monotonic()+120
    while True:
        try:
            server = ModelServer(("127.0.0.1", args.port),args.clients)
            break
        except OSError as exc:
            if not args.await_handoff or exc.errno!=errno.EADDRINUSE or time.monotonic() >= until:
                raise
            time.sleep(0.05)
    with server:
        print("serving", args.port, args.clients, flush=True)
        server.serve_forever()
