"""First run asks the setup questions in order, each with a default and
skippable with Esc, saving each answer as it is given. Answers already on
disk are not asked again, `axio setup <step>` asks one, and with CI set
nothing is asked."""
import http.server, json, os, pty, select, sys, threading, time
import loopback  # noqa: F401  (skips a 35 s reverse lookup on macOS)
BIN, HOME = sys.argv[1], sys.argv[2]

class Models(http.server.BaseHTTPRequestHandler):
    """Stands in for the provider's model list, so nothing leaves the machine."""
    protocol_version = 'HTTP/1.0'
    def do_GET(self):
        ids = ['claude-haiku-5-5', 'claude-opus-5-5']
        body = json.dumps({'data': [{'id': i, 'display_name': i} for i in ids], 'has_more': False}).encode()
        self.send_response(200); self.send_header('content-type', 'application/json')
        self.send_header('content-length', str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
server = http.server.HTTPServer(('127.0.0.1', 0), Models)
threading.Thread(target=server.serve_forever, daemon=True).start()

env = {k: v for k, v in os.environ.items()
       if not k.startswith(('ANTHROPIC_', 'AXIO_', 'OPENAI_', 'OPENROUTER_', 'OLLAMA_', 'OPENCODE_', 'CI'))
       and not k.endswith(('_API_KEY', '_BASE_URL'))}
env.update(NO_COLOR='1', TERM='xterm', COLUMNS='120',
           ANTHROPIC_BASE_URL=f'http://127.0.0.1:{server.server_port}')
ok = lambda name, v: print(('PASS ' if v else 'FAIL ') + name)

def run(home, args=('--no-session',), extra=None):
    os.makedirs(os.path.join(home, 'user'), exist_ok=True)
    pid, fd = pty.fork()
    if pid == 0:
        os.execve(BIN, [BIN, *args], dict(env, AXIO_HOME=home, HOME=os.path.join(home, 'user'), **(extra or {})))
    state = {'out': b''}
    def read(timeout):
        r, _, _ = select.select([fd], [], [], timeout)
        if r:
            try: state['out'] += os.read(fd, 4096)
            except OSError: return False
        return True
    def seen(t, timeout=5):
        """Anywhere in what was printed so far, waiting for it if need be."""
        end = time.time() + timeout
        while t.encode() not in state['out'] and time.time() < end:
            if not read(0.05): break
        return t.encode() in state['out']
    def since(mark, t, timeout=5):
        """Printed after `mark` bytes of output."""
        end = time.time() + timeout
        while t.encode() not in state['out'][mark:] and time.time() < end:
            if not read(0.05): break
        return t.encode() in state['out'][mark:]
    def exited(timeout=5):
        end = time.time() + timeout
        while time.time() < end:
            read(0.05)
            done, status = os.waitpid(pid, os.WNOHANG)
            if done: return os.waitstatus_to_exitcode(status)
        return None
    def prompt():
        """The prompt takes /help: no question is open any more."""
        mark = len(state['out'])
        os.write(fd, b'/help\r')
        return since(mark, 'Esc stops a turn')
    return fd, state, seen, since, exited, prompt

def load(home, name):
    p = os.path.join(home, name)
    return json.load(open(p)) if os.path.exists(p) else {}

# A fresh home: every question, in order.
H = os.path.join(HOME, 'fresh')
fd, state, seen, since, exited, prompt = run(H)
ok('sign-in comes first', seen('Sign in to') and seen('OpenRouter'))
os.write(fd, b'\r')
ok('asks for the key', seen('API key for Anthropic'))
os.write(fd, b'sk-test-0000\r')
ok('the key is saved at once', seen('saved anthropic') and load(H, 'auth.json')['anthropic']['apiKey'] == 'sk-test-0000')
ok('then that provider\'s models', seen('Default model') and seen('claude-haiku-5-5'))
mark = len(state['out'])
os.write(fd, b'\r')
ok('Enter takes the recommended model', since(mark, 'Profile') and load(H, 'settings.json').get('model') == 'anthropic/claude-opus-5-5')
ok('nothing to import is not asked', b'Import from other tools' not in state['out'])
ok('profiles are explained', seen('minimal') and seen('standard') and seen('full'))
mark = len(state['out'])
os.write(fd, b'\x1b')
ok('Esc skips the profile', since(mark, 'Theme') and 'profile' not in load(H, 'settings.json'))
mark = len(state['out'])
os.write(fd, b'\r')
ok('the theme defaults to none with NO_COLOR', since(mark, 'Pieces') and load(H, 'settings.json').get('theme') == 'none')
ok('pieces are offered', seen('desktop app') and seen('dictation'))
mark = len(state['out'])
os.write(fd, b'\r')
ok('no pieces by default', since(mark, 'pieces: none') and load(H, 'pieces.json').get('pieces') == [])
ok('then the prompt', prompt())
os.write(fd, b'\x04'); exited()

# Signed in now: a normal start asks nothing.
fd, state, seen, since, exited, prompt = run(H)
ok('a second start goes straight to the prompt', prompt() and b'Sign in to' not in state['out'] and b'Profile' not in state['out'])
os.write(fd, b'\x04'); exited()

# One step again, with the current answer first.
fd, state, seen, since, exited, prompt = run(H, ('setup', 'theme'))
ok('axio setup theme asks the theme', seen('Theme') and b'Sign in to' not in state['out'])
os.write(fd, b'\x1b[A\r')
ok('and only the theme', exited() == 0 and b'Pieces' not in state['out'])
ok('the answer is saved', load(H, 'settings.json').get('theme') == 'light')

# Answers already on disk are skipped; Esc at sign-in still gets a prompt.
H2 = os.path.join(HOME, 'installed')
os.makedirs(H2)
json.dump({'preset': 'full', 'pieces': []}, open(os.path.join(H2, 'pieces.json'), 'w'))
json.dump({'theme': 'dark'}, open(os.path.join(H2, 'settings.json'), 'w'))
fd, state, seen, since, exited, prompt = run(H2)
ok('sign-in is asked', seen('Sign in to'))
os.write(fd, b'\x1b')
ok('Esc says how to sign in later', seen('/login'))
ok('and reaches the prompt', prompt())
ok('answered questions are skipped', not any(t in state['out'] for t in (b'Default model', b'Profile', b'Theme', b'Pieces')))
ok('nothing was saved', not os.path.exists(os.path.join(H2, 'auth.json')) and load(H2, 'settings.json') == {'theme': 'dark'})
os.write(fd, b'\x04'); exited()

# CI set: one line naming the command, and nothing asked.
fd, state, seen, since, exited, prompt = run(os.path.join(HOME, 'ci'), extra={'CI': 'true'})
code = exited()
ok('CI exits non-zero', code not in (0, None))
ok('CI names ax setup', b'not signed in; run ax setup' in state['out'] and b'Sign in to' not in state['out'])
