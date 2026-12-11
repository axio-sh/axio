"""`axio hi` at a terminal still shows the prompt after the reply."""
import http.server
import json
import os
import pty
import select
import sys
import threading
import time

import loopback  # noqa: F401

BIN, HOME = sys.argv[1], os.path.abspath(sys.argv[2])
os.makedirs(HOME, exist_ok=True)


class Stub(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *_a):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        body = (
            'data: {"choices":[{"delta":{"content":"fine"},"finish_reason":"stop"}]}\n\n'
            "data: [DONE]\n\n"
        )
        self.wfile.write(body.encode())


srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Stub)
threading.Thread(target=srv.serve_forever, daemon=True).start()
env = dict(
    os.environ,
    AXIO_HOME=HOME,
    AXIO_MODEL="stub/test",
    STUB_BASE_URL=f"http://127.0.0.1:{srv.server_port}",
    NO_COLOR="1",
    TERM="xterm",
)
pid, fd = pty.fork()
if pid == 0:
    os.chdir(HOME)
    os.execve(BIN, [BIN, "hi"], env)
out = b""
end = time.time() + 8
while time.time() < end and b"fine" not in out:
    if select.select([fd], [], [], 0.05)[0]:
        try:
            out += os.read(fd, 65536)
        except OSError:
            break
# Give the following prompt a moment to be drawn.
end = time.time() + 2
while time.time() < end:
    if select.select([fd], [], [], 0.05)[0]:
        try:
            out += os.read(fd, 65536)
        except OSError:
            break
os.write(fd, b"\x04")
text = out.decode(errors="replace")
reply = text.find("fine")
prompt = text.find("\r\x1b[2C", reply if reply >= 0 else 0)
print(("PASS " if reply >= 0 and prompt > reply else "FAIL ") + "prompt after axio hi")
