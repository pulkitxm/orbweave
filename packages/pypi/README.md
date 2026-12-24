# orbweave

The Python package for [orbweave](https://orbweave.pulkit.page), an agent-first browser with Spaces. It downloads the orbweave release binary for your platform from GitHub Releases, checks it against the release `SHA256SUMS`, and runs it. It has no dependencies.

```sh
uvx orbweave --version
pipx install orbweave
uv tool install orbweave
```

Use it as an MCP server in an agent config with `uvx orbweave mcp`.

The binary is stored next to the `orbweave` command of the environment (or in your user cache when that folder is read only) the first time it runs. Updates come from the package manager: `uv tool upgrade orbweave` or `pipx upgrade orbweave`.

On Linux, orbweave needs GTK 4 and WebKitGTK 6.0 from your distribution. On macOS, this package installs the command only; use `brew install pulkitxm/tap/orbweave` or the install script for the app.

| Variable | Effect |
|---|---|
| `ORBWEAVE_BINARY` | run this binary instead of downloading one |
| `ORBWEAVE_RELEASES_URL` | download from a mirror of `https://github.com/pulkitxm/orbweave/releases` |

mcp-name: io.github.pulkitxm/orbweave
