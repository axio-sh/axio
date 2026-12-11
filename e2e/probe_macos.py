"""Throwaway probe: where do ~35 s per e2e script go on hosted macOS?"""
import os, socket, subprocess, sys, tempfile, time, json, threading, http.server
BIN = os.path.abspath(sys.argv[1])
def t(label, fn):
    s = time.time(); r = fn(); print(f'{time.time()-s:7.2f}s  {label}', flush=True); return r
t('socket.getfqdn(127.0.0.1)', lambda: socket.getfqdn('127.0.0.1'))
t('socket.gethostname()', socket.gethostname)
t('getfqdn()', lambda: socket.getfqdn())
class Stub(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.0'
    def log_message(self, *a): pass
    def do_POST(self):
        self.rfile.read(int(self.headers['content-length']))
        self.send_response(200); self.send_header('content-type', 'text/event-stream'); self.end_headers()
        self.wfile.write(f'data: {json.dumps({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]})}\n\ndata: [DONE]\n\n'.encode())
srv = t('ThreadingHTTPServer bind', lambda: http.server.ThreadingHTTPServer(('127.0.0.1', 0), Stub))
threading.Thread(target=srv.serve_forever, daemon=True).start()
root = tempfile.mkdtemp()
for d in ('home', 'tmp', 'cfg', 'cache', 'data', 'state', 'ax'): os.makedirs(f'{root}/{d}')
base = {'AXIO_HOME': f'{root}/ax', 'AXIO_MODEL': 'stub/test', 'STUB_BASE_URL': f'http://127.0.0.1:{srv.server_port}', 'NO_COLOR': '1'}
inherited = dict(os.environ, **base)
clean = {'PATH': os.environ['PATH'], 'HOME': f'{root}/home', 'TMPDIR': f'{root}/tmp', 'XDG_CONFIG_HOME': f'{root}/cfg',
         'XDG_CACHE_HOME': f'{root}/cache', 'XDG_DATA_HOME': f'{root}/data', 'XDG_STATE_HOME': f'{root}/state', 'TERM': 'xterm-256color', 'LC_ALL': 'C', **base}
only_home = dict(inherited, HOME=f'{root}/home')
def run(args, env):
    return lambda: subprocess.run([BIN, *args], env=env, cwd=f'{root}/home', stdin=subprocess.DEVNULL, capture_output=True, timeout=120).returncode
for name, env in (('inherited', inherited), ('clean', clean), ('inherited but HOME', only_home)):
    t(f'axio --version  [{name}]', run(['--version'], env))
    t(f'axio -p hello   [{name}]', run(['--no-session', '-p', 'hello'], env))
    t(f'axio -p hello again [{name}]', run(['--no-session', '-p', 'hello'], env))
t('bash -lc true [inherited]', lambda: subprocess.run(['bash', '-lc', 'true'], env=inherited).returncode)
t('bash -c true [inherited]', lambda: subprocess.run(['bash', '-c', 'true'], env=inherited).returncode)
t('git config -l [inherited]', lambda: subprocess.run(['git', 'config', '-l'], env=inherited, capture_output=True).returncode)
print('HOME', os.environ.get('HOME'), 'TMPDIR', os.environ.get('TMPDIR'), 'SHELL', os.environ.get('SHELL'), flush=True)
