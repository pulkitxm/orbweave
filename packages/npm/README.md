# orbweave

The npm package for [orbweave](https://orbweave.pulkit.page), an agent-first browser with Spaces. It downloads the orbweave release binary for your platform from GitHub Releases, checks it against the release `SHA256SUMS`, and runs it. It has no dependencies.

```sh
npm i -g @pulkitxm/orbweave
orbweave --version
```

Run it without installing, for example as an MCP server in an agent config:

```sh
npx -y @pulkitxm/orbweave mcp
```

The binary is stored inside the package (or in your user cache when the package folder is read only) the first time it runs. Updates come from npm: `npm i -g @pulkitxm/orbweave@latest`.

On Linux, orbweave needs GTK 4 and WebKitGTK 6.0 from your distribution. On macOS, this package installs the command only; use `brew install pulkitxm/tap/orbweave` or the install script for the app.

| Variable | Effect |
|---|---|
| `ORBWEAVE_BINARY` | run this binary instead of downloading one |
| `ORBWEAVE_RELEASES_URL` | download from a mirror of `https://github.com/pulkitxm/orbweave/releases` |
| `ORBWEAVE_SKIP_DOWNLOAD` | skip the download during `npm install` |

mcp-name: io.github.pulkitxm/orbweave
