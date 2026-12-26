# tuiw

[![Crates.io](https://img.shields.io/crates/v/tuiw.svg)](https://crates.io/crates/tuiw)
[![Documentation](https://docs.rs/tuiw/badge.svg)](https://docs.rs/tuiw)
[![License](https://img.shields.io/crates/l/tuiw.svg)](https://github.com/conao3/rust-tuiw/blob/master/LICENSE)

![rust-tuiw](./.github/img/thumbnail.png)

TUI applications wrapper with tmux for headless operation.

The name `tuiw` stands for TUI wrapper.

## Overview

rust-tuiw is a simple CLI wrapper around tmux that enables headless interaction with TUI (Terminal User Interface) applications. It provides an easy-to-use interface for programmatic control and automation of interactive terminal applications.

## Getting Started

### Prerequisites

- Rust toolchain (see `rust-toolchain.toml` for the pinned version)
- tmux
- NixOS users: Use `nix develop` for development environment

### Installation

Install via crates.io.

```bash
cargo install tuiw
```

or run it from the Nix flake, which falls back to its own tmux when none is in `PATH`.

```bash
nix shell github:conao3/rust-tuiw
```

or install from source.

```bash
git clone https://github.com/conao3/rust-tuiw.git
cd rust-tuiw
cargo build --release
./target/release/tuiw --help
```

### Basic Usage

tuiw takes arguments in the AWS CLI grammar: `tuiw [global options] session <subcommand> [--parameter value ...]`. Every parameter is named (`--kebab-case`), booleans come in `--flag` / `--no-flag` pairs, and file-enabled string parameters such as `--command` and `--cwd` read a value starting with `file://` from that file (`file:///dev/stdin` reads stdin; the content must be UTF-8 without NUL bytes). `--text` and `--contains` always take literal strings.

#### 1. Create a Session

Create a new TUI session by specifying the command to run:

```bash
tuiw session create-session --command bash
```

This prints the session ID (8 character hex format):

```json
{
  "SessionId": "2a638ef5"
}
```

The command returns once the program waits for input or another event, or after 2 seconds if it stays busy. If the program exits before that, `create-session` fails with exit code 254 and leaves no session behind.

You can also specify a working directory, and take the ID alone with `jq`:

```bash
tuiw session create-session --command vim --cwd /path/to/project | jq -r .SessionId
```

#### 2. List Sessions

List active tmux sessions whose names match `tuiw-` followed by an 8-character lowercase hex ID. Other session names are skipped:

```bash
tuiw session list-sessions
tuiw session list-sessions --output text
```

Each entry of `Sessions` has `SessionId`, `Command` and `Cwd`. If a matching session was created outside `tuiw` and has no metadata, `Command` and `Cwd` are empty.

#### 3. Send Keys

Send keyboard input to a session. `--keys` takes one or more values that are passed to `tmux send-keys` in order. By default, Enter is sent after the keys:

```bash
tuiw session send-keys --session-id 2a638ef5 --keys "echo hello"
```

Use `--text` to send input literally. This preserves text such as `Down`, a
leading dash, or a trailing semicolon. `--keys` still interprets key names. tmux
rejects input longer than about 16 KB in one call; split longer text over several calls.

```bash
tuiw session send-keys --session-id 2a638ef5 --text Down
tuiw session send-keys --session-id 2a638ef5 --text --example --no-newline
tuiw session send-keys --session-id 2a638ef5 --keys=--example --no-newline
```

If the pane is in a tmux mode such as copy mode, `send-keys` leaves the mode first so that the input reaches the program.

To send keys without Enter, use `--no-newline`:

```bash
tuiw session send-keys --session-id 2a638ef5 --keys i --no-newline
tuiw session send-keys --session-id 2a638ef5 --keys Escape --no-newline
```

#### 4. View Screen

Capture the current screen content with colors (default). The screen is in `Screen`. Invalid UTF-8 bytes in tmux screen output are replaced with the Unicode replacement character rather than failing the whole capture:

```bash
tuiw session get-screen --session-id 2a638ef5 | jq -r .Screen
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

## Development

See `Makefile` for available commands:
- `make build` - Build the project
- `make run` - Run the application
- `make test` - Run tests
- `make check` - Run cargo check
- `make clippy` - Run clippy lints
- `make fmt` - Format code
- `make treefmt` - Format Rust and Nix code with `nix fmt`
- `make ci` - Run the format check, clippy, and tests as CI does

## Release

Run the `Release` workflow from `master`. It bumps the version, pushes the commit and the tag, publishes the crate to crates.io, and attaches the binaries to the GitHub Release (`PUBLISHING.md`).

```bash
gh workflow run release.yml --ref master -f version_bump=patch
```

## License

Apache-2.0
