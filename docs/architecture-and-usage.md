# tuiw Architecture and Usage

Extended examples, architecture, and use cases for `tuiw`. See [README.md](../README.md) for quick start.

```

To capture without colors, use `--no-color`:

```bash
tuiw session get-screen --session-id 2a638ef5 --no-color | jq -r .Screen
```

Use `--history` (paired with `--no-history`, default) to include scrollback above the visible screen, and `--join-lines` (paired with `--no-join-lines`, default) to join wrapped lines into a single line:

```bash
tuiw session get-screen --session-id 2a638ef5 --history --no-color | jq -r .Screen
tuiw session get-screen --session-id 2a638ef5 --join-lines --no-color | jq -r .Screen
```

#### 5. Wait for Screen

Wait until the session screen contains a non-empty literal substring (`--contains`), stays unchanged for a duration (`--idle-ms`), or both, up to `--timeout-ms` (default 10000 ms):

```bash
tuiw session wait-for-screen --session-id 2a638ef5 --contains READY --timeout-ms 5000
tuiw session wait-for-screen --session-id 2a638ef5 --idle-ms 200
```

`--contains` holds when the scrollback plus the visible screen contains the text, with ANSI colors stripped and wrapped lines joined (text that a soft wrap splits across two rows still matches). It holds at once when the text is already there: the echoed command line and earlier output count. To send a command and then wait for its output, add `--only-new` (paired with `--no-only-new`, default): the command counts the occurrences of the text when it starts and succeeds when a later capture holds more occurrences than the lowest count seen so far (the count can drop when the screen is cleared or the history is trimmed). `--only-new` needs `--contains`.

```bash
tuiw session send-keys --session-id 2a638ef5 --text "make test"
tuiw session wait-for-screen --session-id 2a638ef5 --contains "tests passed" --only-new
```

`--idle-ms` watches the visible screen only; it is meant for static prompts, and a TUI that redraws continuously will never become idle. When both are given, both must hold.

On success, `wait-for-screen` prints `SessionId` and `Screen`, like `get-screen`, but `Screen` has the colors stripped. `Screen` is the visible screen of the same capture that satisfied the conditions; when `--contains` matched only in the scrollback, `Screen` does not show the text. `Screen` keeps wrapped lines split, so text that a soft wrap splits shows with a line break in it. On timeout, it exits with code 254 and prints `wait-for-screen timed out after <ms> ms` and the last visible screen to stderr. When the session ends while waiting, it exits with code 254 and prints `wait-for-screen stopped because session <id> ended` and the last visible screen to stderr.

#### 6. Inspect and Resize a Session

Use `describe-session` to get `SessionId`, `Command`, `Cwd`, `Width`, and `Height` for one session. Width and height are the active tmux window's columns and rows.

```bash
tuiw session describe-session --session-id 2a638ef5
tuiw session resize-session --session-id 2a638ef5 --width 120 --height 40
```

Both dimensions are required and must be between 1 and 1000. Resize uses tmux's manual window size and prints nothing on success; use `describe-session` to read the resulting size. If the window is shared with another tmux session, that session sees the same resized window.

#### 7. Close Session

Terminate a session:

```bash
tuiw session delete-session --session-id 2a638ef5
```

#### Common options

- `--output json|text|table` (default `json`) shapes the output. Output keys are PascalCase. `table` prints `list-sessions` with one row per session.
- `help` works at every level: `tuiw help`, `tuiw session help`, `tuiw session send-keys help`. `--debug` prints the parsed parameters to stderr. `--version` prints the version.
- Exit codes: 0 on success, 252 for a syntax or parameter error, 254 when tmux or the target fails (`tmux` not found in `PATH`, session not found, missing working directory, `create-session` command exited immediately, `wait-for-screen` timeout, session ends during `wait-for-screen`, or another tmux error), 255 for other failures, such as a failed write to stdout (`create-session` then leaves no session behind).

### Example: Automating vim

```bash
# Create a vim session
SESSION_ID=$(tuiw session create-session --command vim | jq -r .SessionId)

# Open a file
tuiw session send-keys --session-id "$SESSION_ID" --keys ":e test.txt"

# Enter insert mode and type
tuiw session send-keys --session-id "$SESSION_ID" --keys i --no-newline
tuiw session send-keys --session-id "$SESSION_ID" --keys "Hello, World!"

# Save and quit
tuiw session send-keys --session-id "$SESSION_ID" --keys Escape --no-newline
tuiw session send-keys --session-id "$SESSION_ID" --keys ":wq"

# Close session
tuiw session delete-session --session-id "$SESSION_ID"
```

### Troubleshooting

**Session not found:**
- Verify the session ID is correct using `tuiw session list-sessions`
- Check if the tmux session still exists with `tmux list-sessions`

**Keys not being sent:**
- By default, Enter is sent after the keys. Use `--no-newline` to suppress it
- Special keys like Escape should be sent with `--no-newline`

**tmux not found:**
- After validating parameters, every `session` subcommand checks `PATH` for an executable `tmux` and exits with code 254 and the message `tmux not found in PATH; install tmux (apt install tmux, brew install tmux, or nix profile install nixpkgs#tmux)` (`help` and `--version` work without tmux)
- On NixOS, use `nix develop`

## Architecture

tuiw is a simple CLI wrapper around tmux. Each tuiw session corresponds to a tmux session with the name pattern `tuiw-{session_id}`.

### How it works

```
┌─────────────────────────────────────┐
│         tuiw CLI                    │
│  (Command line interface)           │
└──────────────┬──────────────────────┘
               │
               │ Direct tmux commands
               │
┌──────────────▼──────────────────────┐
│        tmux Sessions                │
│   ┌──────────────────────┐          │
│   │  tuiw-2a638ef5       │          │
│   │  ┌────────────────┐  │          │
│   │  │   TUI App      │  │          │
│   │  │   (e.g., vim)  │  │          │
│   │  └────────────────┘  │          │
│   └──────────────────────┘          │
│   ┌──────────────────────┐          │
│   │  tuiw-f3b91a2c       │          │
│   │  ┌────────────────┐  │          │
│   │  │   TUI App      │  │          │
│   │  │   (e.g., bash) │  │          │
│   │  └────────────────┘  │          │
│   └──────────────────────┘          │
└─────────────────────────────────────┘
```

### Session Management

- Session IDs are 8-character hexadecimal strings (derived from UUID)
- tmux session names follow the pattern `tuiw-{session_id}`
- Session metadata (command, cwd) is stored in the tmux session options `@tuiw_command` and `@tuiw_cwd`, not in a separate config or state file
- Sessions persist until explicitly closed or tmux server is stopped
- Multiple TUI applications can run simultaneously in separate sessions

## Use Cases

### Primary: Claude Code Automation

Wrapping the interactive Claude Code TUI with rust-tuiw lets you:
- Programmatically send commands
- Monitor output changes
- Automate coding workflows

### General TUI Automation

Since rust-tuiw works with any TUI application, it enables automation for:
- All coding agents (not just Claude Code)
- Interactive CLI tools
- Terminal-based development environments
- Any ncurses/TUI application

## Technology Stack

- **Language**: Rust (edition 2024)
- **CLI Parsing**: clap (AWS CLI grammar)
- **Process Management**: tmux
