<p align="center"><img src=".github/img/thumbnail.png" alt="tuiw: TUI application wrapper around tmux for headless operation" width="880"></p>
<p align="center"><strong>Wrap interactive TUI apps in tmux for headless automation and scripts</strong></p>
<p align="center"><a href="https://crates.io/crates/tuiw"><img src="https://img.shields.io/crates/v/tuiw.svg" alt="Crates.io"></a> <a href="https://docs.rs/tuiw"><img src="https://docs.rs/tuiw/badge.svg" alt="Documentation"></a> <a href="LICENSE"><img src="https://img.shields.io/crates/l/tuiw.svg" alt="License"></a> <a href="https://github.com/conao3/rust-tuiw/stargazers"><img src="https://img.shields.io/github/stars/conao3/rust-tuiw?style=flat" alt="GitHub stars"></a></p>
<p align="center"><a href="#quick-start">Quick start</a> | <a href="#commands">Commands</a> | <a href="#documentation">Documentation</a> | <a href="#license">License</a></p>
<h1>tuiw</h1>

Automating interactive terminal applications such as `claude`, `vim`, or `bash` from shell scripts or AI agents fails when tools require a persistent TTY and screen buffer. `tuiw` runs each target program inside a managed `tmux` session (`tuiw-<8-hex>`) and exposes an AWS-CLI-style command grammar to send input, wait for screen output, and capture terminal state headlessly.

## Quick start

Install `tuiw` (`v0.1.5`) via Cargo or run it directly with Nix (requires `tmux` on `PATH`):

```bash
cargo install tuiw
# or
nix shell github:conao3/rust-tuiw
```

Start a session, wait for a prompt, send input, read the rendered screen, and clean up:

```bash
SESSION=$(tuiw session create-session --command "bash --norc")

tuiw session wait-for-screen --session-id "$SESSION" --contains "$"
tuiw session send-keys --session-id "$SESSION" --text "echo hello from tuiw" --keys Enter
tuiw session wait-for-screen --session-id "$SESSION" --contains "hello from tuiw"
tuiw session get-screen --session-id "$SESSION"

tuiw session delete-session --session-id "$SESSION"
```

Large payloads can be piped through `file:///dev/stdin`:

```bash
printf 'ls -la\n' | tuiw session send-keys --session-id "$SESSION" --text file:///dev/stdin
```

## Commands

All operations follow the `tuiw session <subcommand>` grammar:

| Subcommand | Purpose | Key options |
| --- | --- | --- |
| `create-session` | Launch a TUI in a new `tuiw-<8-hex>` tmux session | `--command` |
| `list-sessions` | List active managed sessions | |
| `describe-session` | Inspect session metadata and dimensions | `--session-id` |
| `resize-session` | Change pane width and height | `--session-id`, `--width`, `--height` |
| `send-keys` | Send raw text or named keys (supports `file:///dev/stdin`) | `--keys`, `--text` |
| `get-screen` | Capture visible pane text or scrollback | `--color`, `--history` |
| `wait-for-screen` | Block until expected text appears on screen | `--contains` |
| `delete-session` | Terminate a managed session | `--session-id` |

## Documentation

See [docs/architecture-and-usage.md](docs/architecture-and-usage.md) for architecture details, key naming, output formatting, and scripting patterns.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
Copyright (c) conao3.
