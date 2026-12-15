//! Help for each command. `axio --help` (crate::HELP) is the short first
//! screen; these hold each command's options in full.

pub(crate) const ASK: &str = "Usage: axio ask [SESSION] [OPTIONS] [PROMPT]
       axio -p [SESSION] [OPTIONS] [PROMPT]

Run one task without a terminal and print the answer. The prompt is the
argument, or the first line of stdin. -p, --print takes the same
options and, without a prompt argument, reads all of stdin as one
prompt, up to 65536 bytes.

Examples:
  axio ask \"Explain what src/main.rs does\"
  axio -p < task.md
  axio ask --continue \"Now add a test for it\"
  axio ask --allow \"shell:cargo test *\" \"Fix the failing test\"

SESSION chooses the session to record into, for axio and axio ask:
  --continue       Continue the latest session in this folder
  --session ID     Continue a session by its id, a unique start of it,
                   or the path of its log
  --new-session ID Start a session with this id, if it is unused

Options:
  --json           Write events as JSON Lines (experimental)
  --model ID       Answer with this model instead of AXIO_MODEL.
                   Use openai:ID, anthropic:ID, opencode-go:ID or
                   NAME:ID for a configured endpoint. Built-in providers
                   use OPENAI_API_KEY, ANTHROPIC_API_KEY or
                   OPENCODE_GO_API_KEY before a saved key
  --reasoning LEVEL
                   Reason at LEVEL: off, minimal, low, medium, high,
                   xhigh or max, or default for the model's own. A level
                   the model lacks becomes the nearest it has, and none
                   is sent to a model whose levels are unknown
  --allow RULE     Run calls that match RULE without approval
  --ask RULE       Require approval for calls that match RULE
  --deny RULE      Refuse calls that match RULE
  -h, --help       Show this help

A RULE names a tool, optionally with a pattern: edit_file,
edit_file:src/** or \"shell:cargo test *\". The tools are read_file,
edit_file, write_file, find_files, search_files, shell, process and
read_output. The process and read_output rules take no pattern. A find_files or
search_files pattern matches the folder or file searched. Deny wins
over ask, and ask over allow. By default reads and searches inside the
working directory run, as do reads of command output the session saved
and polling or stopping the session's background commands. Other
calls, including writes to a background command's input, need
approval, which a headless run cannot give, so it refuses them. A
search never lists a path that a read_file deny rule or a deny rule for
that search tool matches, and search_files never reads a file that a
read_file ask rule matches.

Requests carry AGENTS.md instruction files: a personal one from
~/.config/axio (%APPDATA%\\axio on Windows), then the project's from
the repository root to the working directory.

Settings are JSON files: user-settings.json in that same folder, then
the project's .axio/project-settings.json and .axio/local-settings.json
once you trust its folder. axio asks once, and again when what those
files would apply changes. AXIO_MODEL and flags override them. A
project's settings can choose the model and reasoning level and add ask
and deny rules, but never allow rules or endpoints.

Exit status: 0 success, 1 failure, 2 usage or input error, 130 interrupted.";

pub(crate) const AUTH: &str = "Usage: axio auth set PROVIDER [--stdin]
       axio auth list
       axio auth remove PROVIDER

Save a provider's key so axio can use it without a variable. PROVIDER
is openai, anthropic or opencode-go. A set OPENAI_API_KEY,
ANTHROPIC_API_KEY or OPENCODE_GO_API_KEY comes before a saved key.

Examples:
  axio auth set anthropic            Type the key at a hidden prompt
  axio auth set openai --stdin < key.txt
  axio auth list                     See where each key comes from
  axio doctor                        Check the default model's key

  set PROVIDER     Save a key at the hidden prompt, which
                   waits 5 minutes; a key is never an argument
    --stdin        Read the key from a pipe instead, up to 4096 bytes
  list             Show whether each provider's key is available, and
                   whether it comes from its variable or was saved,
                   never the key itself
  remove PROVIDER  Delete the saved key for PROVIDER
  -h, --help       Show this help";

pub(crate) const MODELS: &str = "Usage: axio models [--json] [WORD...]

List the models /model offers, with each one's window, prices and
reasoning levels where known, and the variable its key needs when that
is unset. WORDs keep the models whose provider:id holds every one.

Examples:
  axio models                  Every model Axio knows
  axio models anthropic        Only Anthropic's models
  axio ask --model openai:ID \"...\"
                               Use one for a task

  --json       One JSON object per line
  -h, --help   Show this help

To choose a default, use /model in a session, where Ctrl+S saves it, or
set AXIO_MODEL or model in user-settings.json.";

pub(crate) const DOCTOR: &str = "Usage: axio doctor [--json]

Check the folders, settings, project trust, default model, its key and
the endpoints, with a fix for each problem. Exits 1 when a check fails.

Examples:
  axio doctor                  Read the report and follow each Fix
  axio auth set openai         Save a key the report says is missing
  axio doctor --json           One JSON object per check

  --json       One JSON object per line
  -h, --help   Show this help";

pub(crate) const SESSIONS: &str = "Usage: axio sessions [--search TEXT] [--limit N] [--json]
       axio sessions export (ID | --latest) [--full] [--output FILE]

List this folder's sessions, newest first: id, when each was last
written in UTC, turns and first prompt. Reads the logs only and opens
no connection.

Examples:
  axio sessions --search parser    Find a session by its prompts
  axio --session ID                Continue it in a terminal
  axio ask --session ID \"...\"      Continue it without one
  axio sessions export --latest -o session.md

  --search TEXT  Only sessions with a prompt that contains TEXT,
                 ignoring case
  --limit N      List at most N sessions (default 50)
  --json         One JSON object per line: id, modified, turns,
                 partial, state and first
  -h, --help     Show this help
  export         Write a session as Markdown; see
                 axio sessions export --help";

pub(crate) const EXPORT: &str =
    "Usage: axio sessions export (ID | --latest) [--full] [--output FILE]

Write a session as Markdown to stdout: each prompt, reply and tool call
of its active branch. Credentials are redacted; reasoning and settings
are left out.

Examples:
  axio sessions export --latest
  axio sessions export --latest --full -o session.md
  axio sessions export ID > session.md

  ID | --latest  The session by id, unique start or log path, or the
                 latest in this folder
  --full         Add each call's arguments and output
  -o, --output FILE
                 Write a new file instead; an existing one is kept
  -h, --help     Show this help";
