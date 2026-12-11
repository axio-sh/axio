import time as _T, sys as _S, atexit as _A; _T0=_T.time()
def _M(l): print(f'[{_T.time()-_T0:6.2f}s] {l}', file=_S.stderr, flush=True)
_A.register(lambda: _M('atexit'))
"""-p with a prompt argument must not hang on a stdin that stays open, and must still read late input."""
import http.server, json, os, subprocess, sys, threading, time
BIN, HOME = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
_M('line 3')
seen = []
_M('line 4')
class Stub(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.0'
    def log_message(self, *a): pass
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['content-length']))); seen.append(json.dumps(body['messages']))
        self.send_response(200); self.send_header('content-type', 'text/event-stream'); self.end_headers()
        self.wfile.write(f'data: {json.dumps({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]})}\n\ndata: [DONE]\n\n'.encode())
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Stub)
_M('line 12')
threading.Thread(target=srv.serve_forever, daemon=True).start()
_M('line 13')
env = dict(os.environ, AXIO_HOME=HOME, AXIO_MODEL='stub/test', STUB_BASE_URL=f'http://127.0.0.1:{srv.server_port}', NO_COLOR='1')
_M('line 14')
checks = []
_M('line 15')
def ok(name, passed):
    checks.append(passed)
    print(('PASS ' if passed else 'FAIL ') + name)
os.makedirs(HOME, exist_ok=True)
_M('line 19')
# stdin open, nothing ever written
t = time.time()
_M('line 21')
import tempfile
fo, fe = tempfile.TemporaryFile(), tempfile.TemporaryFile()
_M('line 23')
p = subprocess.Popen([BIN, '--no-session', '-p', 'hello there'], stdin=subprocess.PIPE, stdout=fo, stderr=fe, env=env, cwd=HOME)
_M('line 24')
try:
    p.wait(timeout=15); took = time.time() - t  # stdin stays open: nothing is written or closed
except subprocess.TimeoutExpired:
    p.kill(); p.wait(); took = 99
fo.seek(0); fe.seek(0); out, err = fo.read(), fe.read()
_M('line 29')
ok(f'an open, silent stdin does not hang ({took:.1f}s)', took < 10 and b'ok' in out)
_M('line 30')
ok('it says stdin was skipped', b'stdin' in err)
_M('line 31')
# input that arrives after a second is still read
p = subprocess.Popen([BIN, '--no-session', '-p', 'review this'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, cwd=HOME)
_M('line 33')
time.sleep(1); p.stdin.write(b'LATE-DIFF-TEXT\n'); p.stdin.close()
_M('line 34')
p.wait(timeout=15)
_M('line 35')
ok('late piped input is still read', 'LATE-DIFF-TEXT' in seen[-1] and 'review this' in seen[-1])
_M('line 36')
sys.exit(0 if all(checks) else 1)
_M('line 37')
