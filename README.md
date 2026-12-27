# orbweave

A tiny, agent-first browser with Spaces, built in Rust on the OS web engine.

> I'm planning to use this browser as my personal browser, so this is not a final release yet. I will keep adding bug fixes. It is in active development and not ready for personal use.

## Install

| Platform | Command |
|---|---|
| macOS | `brew install --cask pulkitxm/tap/orbweave` |
| macOS, Linux | `curl -LsSf https://orbweave.pulkit.page/install.sh \| sh` |
| Windows | `scoop bucket add pulkitxm https://github.com/pulkitxm/scoop-bucket; scoop install orbweave` |
| Windows | `powershell -c "irm https://orbweave.pulkit.page/install.ps1 \| iex"` |
| Rust | `cargo install orbweave --locked` |
| Linux | `sudo snap install orbweave` |
| Docker | `docker run --rm ghcr.io/pulkitxm/orbweave --headless` |

More channels and the release files: [install docs](https://orbweave.pulkit.page/docs/install/) and [GitHub Releases](https://github.com/pulkitxm/orbweave/releases).

Coming from Arc? [Move from Arc to orbweave](https://orbweave.pulkit.page/move-from-arc/) has the steps.

## Features

- **Light:** uses the system web engine, lazy tabs, tab sleeping and auto-archive.
- **Spaces:** separate cookies, storage, theme, pinned tabs and folders per Space.
- **Arc-style UI:** vertical sidebar, command bar, split view and peek.
- **Agent-first:** every action is available through the CLI, MCP and skills.
- **Background agents:** agents work in hidden tabs with your logged-in sessions, in parallel.
- **Sign-in vault:** passwords and 2FA codes in the OS keychain, filled without exposing them.
- **Terminal mode:** `orbweave term` browses inside the terminal, over SSH too.
- **Demo recording:** record tabs to video with cursor, clicks and captions.
- **Backups:** encrypted, scheduled backups to a folder, iCloud Drive, other cloud folders or GitHub.

## License

MIT
