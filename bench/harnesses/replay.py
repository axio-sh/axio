"""Replay one deterministic text fixture over both OpenAI SSE transports."""

import json
import time

from run import Model

PROMPT = "BENCH_STREAM"
MODEL = "test"
KEY = "bench-dummy"


def chunks(first, count, *, newline_rich=False):
    # Keep the same markers and paragraph separator in both fixtures.
    for offset in range(count):
        word = f"w{first + offset:05d}"
        yield word, word + ("\n\n" if newline_rich or offset % 12 == 11 else " ")


class Replay(Model):
    def do_GET(self):
        self.server.gets.append(self.path)
        if self.path.split("?")[0] != "/v1/models":
            self.send_error(404)
            return
        body = json.dumps({"object": "list", "data": [
            {"id": MODEL, "object": "model", "created": 0, "owned_by": "bench"},
        ]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        srv = self.server
        path = self.path.split("?")[0]
        if path not in ("/v1/chat/completions", "/v1/responses"):
            self.send_error(404)
            return
        size = int(self.headers["Content-Length"])
        body = json.loads(self.rfile.read(size))
        messages = body.get("messages", body.get("input", []))
        last = next((item["content"] for item in reversed(messages)
                     if item.get("role") == "user"), "")
        if isinstance(last, list):
            last = "".join(part.get("text", "") for part in last)
        title = not body.get("tools") and (
            last.startswith("Here is the first message of the conversation:")
            or last.startswith("Generate a concise, single-line task title")
        )
        records = srv.auxiliary if title else srv.requests
        index = len(records)
        authorized = self.headers.get("Authorization") == f"Bearer {KEY}"
        prior = json.dumps(messages[:-1])
        record = {
            "path": path, "model": body.get("model"), "bytes": size,
            "items": len(messages), "authorized": authorized, "complete": False,
            "prior_prompts": sum(f"{PROMPT} {i:02d}" in prior
                                 for i in range(1, len(srv.requests) + 1)),
        }
        records.append(record)
        if not authorized or body.get("model") != MODEL or body.get("stream") is not True:
            self.send_error(400, "Expected the benchmark model, dummy key and streaming")
            return
        if title:
            count, reply = 1, [("", "Benchmark session")]
        elif index < len(srv.turns) and last == f"{PROMPT} {index + 1:02d}":
            count = srv.turns[index]
            reply = chunks(sum(srv.turns[:index]), count, newline_rich=srv.newline_rich)
        else:
            self.send_error(400, "Unexpected benchmark turn")
            return

        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        send = self.responses_stream if path.endswith("/responses") else self.completions
        try:
            send(f"{'title' if title else 'turn'}-{index}", reply, count)
        except (BrokenPipeError, ConnectionResetError):
            return
        record["completed_at"] = time.perf_counter()
        record["complete"] = True

    def event(self, data, name=None):
        prefix = f"event: {name}\n" if name else ""
        self.wfile.write(f"{prefix}data: {json.dumps(data, separators=(',', ':'))}\n\n".encode())
        self.wfile.flush()

    def send_chunks(self, reply, emit):
        deadline = time.perf_counter()
        for word, text in reply:
            time.sleep(max(0, deadline - time.perf_counter()))
            sent_at = time.perf_counter()
            emit(text)
            if word:
                self.server.sent.append((word, sent_at))
            deadline = sent_at + self.server.interval

    def completions(self, turn, reply, count):
        def emit(delta, finish=None):
            self.event({
                "id": f"chatcmpl-bench-{turn}", "object": "chat.completion.chunk",
                "created": 0, "model": MODEL, "choices": [
                    {"index": 0, "delta": delta, "finish_reason": finish},
                ],
            })

        emit({"role": "assistant"})
        self.send_chunks(reply, lambda text: emit({"content": text}))
        emit({}, "stop")
        self.event({
            "id": f"chatcmpl-bench-{turn}", "object": "chat.completion.chunk",
            "created": 0, "model": MODEL, "choices": [],
            "usage": {"prompt_tokens": 32, "completion_tokens": count, "total_tokens": 32 + count},
        })
        self.wfile.write(b"data: [DONE]\n\n")

    def responses_stream(self, turn, reply, count):
        response = {
            "id": f"resp_bench_{turn}", "object": "response", "created_at": 0,
            "model": MODEL, "status": "in_progress", "output": [],
        }
        item = {
            "id": f"msg_bench_{turn}", "type": "message", "role": "assistant",
            "status": "in_progress", "content": [],
        }
        part = {"type": "output_text", "text": "", "annotations": []}
        sequence = 0

        def emit(kind, **fields):
            nonlocal sequence
            self.event({"type": kind, "sequence_number": sequence, **fields}, kind)
            sequence += 1

        location = {"item_id": item["id"], "output_index": 0, "content_index": 0}
        emit("response.created", response=response)
        emit("response.output_item.added", output_index=0, item=item)
        emit("response.content_part.added", **location, part=part)

        def delta(text):
            part["text"] += text
            emit("response.output_text.delta", **location, delta=text)

        self.send_chunks(reply, delta)
        emit("response.output_text.done", **location, text=part["text"])
        emit("response.content_part.done", **location, part=part)
        item.update(status="completed", content=[part])
        emit("response.output_item.done", output_index=0, item=item)
        response.update(status="completed", output=[item], usage={
            "input_tokens": 32, "input_tokens_details": {"cached_tokens": 0},
            "output_tokens": count, "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": 32 + count,
        })
        emit("response.completed", response=response)
