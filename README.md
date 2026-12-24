# orbweave

A tiny, agent-first browser with Spaces.

orbweave is a Rust shell on the operating system's own web engine: WebKit on macOS, WebView2 on Windows, WebKitGTK on Linux. No bundled Chromium, so it stays small and light on memory, CPU and battery.

It has an Arc-style sidebar with Spaces for people, and every action a person can take is also a tool for agents through a CLI, an MCP server and skills. Agents can work in background tabs that reuse your logged-in sessions without touching your window.

> Status: early development. Nothing to install yet.

## Goals

- **Light:** lazy tabs, tab sleeping, auto-archive, near-zero dependencies, OS-provided crypto.
- **Spaces:** each Space has its own cookies and storage, theme, pinned tabs and folders.
- **Agent-first:** one command registry drives the UI, shortcuts, command bar, CLI, MCP and HTTP API, so agents can do anything a person can.
- **Your data, backed up:** encrypted backups of settings and sessions to a folder, iCloud Drive, other cloud folders or a private GitHub repo, on a schedule.

## Platforms

- macOS 26 or newer (Apple Silicon and Intel)
- Windows 11 (x64, arm64)
- Linux with GTK 4 and WebKitGTK 6.0

## Repository layout

| Path | What it holds |
|---|---|
| `crates/orbweave` | The binary: browser, CLI and MCP server in one |
| `crates/core` | Spaces, tabs, folders, settings, lifecycle policies, persistence |
| `crates/registry` | The command registry, parameter shapes, CLI parsing, tool and doc generation |
| `crates/platform` | Windows, menus and webviews on raw OS APIs (macOS, Windows, Linux) |
| `crates/engine` | The in-page automation runtime: snapshots, refs, actions, waits, extraction |
| `crates/net` | HTTP, WebSocket, SSE, JSON-RPC, MCP and local IPC |
| `crates/backup` | Backup format, encryption, targets, scheduling, browser import |
| `crates/ui` | The browser chrome: sidebar and command bar |
| `crates/sys` | OS primitives: randomness, hashing, encoding, paths |
| `crates/xtask` | Repository checks used by CI |

## Development

```sh
cargo test --workspace
cargo xtask policy
```

## License

MIT
