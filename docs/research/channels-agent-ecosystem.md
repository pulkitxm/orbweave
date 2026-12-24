# Agent ecosystem channels: registries, plugins, skills and `install-agent`

Status: research, December 24, 2026. `orbweave` is the product name (see `naming.md`), `Orbweave` its display form. The CLI binary is `orbweave`, the stdio MCP server is `orbweave mcp`, the HTTP MCP server is `orbweave mcp --http` (see `agent-features.md` section 9), the skill is `orbweave`. This document complements `packaging-distribution.md` (which covers brew, winget, npm, PyPI and the other binary carriers, and section 8.6 of which sketched the MCP Registry): here the subject is every channel through which an AI agent, or the human setting one up, discovers, installs and uses the browser.

Nothing was compiled for this research. Every config path and shape below was checked against the vendor documentation or a maintained cross-agent tool on the date above, unless the row is marked "unverified".

---

## 0. TL;DR

1. **The agent landscape moved a lot in 2026.** Cursor is now Grok Build (SpaceX/xAI, Nov 30), Windsurf is now Devin Desktop, Gemini CLI was replaced by Antigravity CLI for free users (June 18), Smithery's API and CLI shut down (Oct 31), PulseMCP paused submissions, Docker archived its `docker/mcp-registry` repo (Dec 16), and Anthropic's directory stopped accepting desktop extensions (MCPB). Older guides are wrong in many places. Section 1 lists the changes.
2. **Two open standards now carry most of the weight.** The **official MCP Registry** (`registry.modelcontextprotocol.io`) is the upstream that VS Code, GitHub, Devin Desktop, Zed, PulseMCP and others pull from. **Agent Skills** (`SKILL.md`, agentskills.io) is read by about 50 agents, most of them from the shared `~/.agents/skills/` and `.agents/skills/` directories. Publishing one `server.json` and one skill covers most of the ecosystem.
3. **A third standard covers plugins:** **Agent Plugins 1.1** (agent-plugins.org: root `plugin.json` + `skills/` + `mcp.json` + `hooks.json`), backed by Amazon, Cursor/Grok, Microsoft, OpenAI and Vercel. Codex, ChatGPT desktop, VS Code and Copilot CLI read it. Claude Code still uses its own `.claude-plugin/` format, and Antigravity CLI uses its own `plugin.json` plus an importer. One plugin repo can carry all three manifests side by side (section 5.1).
4. **Publish in this order:** (a) MCP Registry `server.json` as `io.github.pulkitxm/orbweave` listing npm, PyPI, cargo, OCI and MCPB packages, published by GitHub OIDC from the release workflow; (b) one plugin repo `pulkitxm/agent-plugins` acting as a Claude Code marketplace, a Codex marketplace and a Copilot marketplace at once; (c) the skill embedded in the binary; (d) directory submissions (Anthropic directory as a plugin bundle, OpenAI plugin directory as a desktop-only/skills-only plugin, Cline marketplace, Glama claim, Zed and Gemini/Antigravity galleries, Kiro, Goose).
5. **Ship `orbweave install-agent`**: one idempotent command that detects about 25 agent clients, writes our MCP entry into each native config (JSON, JSONC, TOML or YAML), installs the skill into each skills directory, records what it wrote in a state file, and supports `--all`, `--dry-run`, `--uninstall`, `--json`, `--scope project`, `--via plugin` and `--print`. Design in section 8. Every package manager's post-install message points at it.
6. **Skip ChatGPT web connectors and Copilot cloud agent as auto-install targets.** ChatGPT's public directory only accepts remote HTTPS servers with OAuth and no static tokens, which is wrong for a browser holding the user's logged-in sessions. Copilot cloud agent runs on a GitHub runner, so `install-agent` can only print the JSON and a `copilot-setup-steps.yml`.

---

## 1. What changed in 2026 (read before trusting any older guide)

| Change | Date | Effect on us | Source |
|---|---|---|---|
| Cursor acquired by SpaceX/xAI, renamed **Grok Build**. Desktop app keeps `~/.cursor/mcp.json`, `.cursor/mcp.json` and the `cursor://anysphere.cursor-deeplink/...` scheme; the Grok Build TUI uses `~/.grok/config.toml` | Aug 14 (close), Nov 30 (rename) | Two targets: `cursor` (desktop, JSON) and `grok` (TUI, TOML). Docs moved to docs.grok.com | [the-decoder](https://the-decoder.com/spacexsi-absorbs-cursor-into-grok-build-retiring-the-brand-it-bought-for-60-billion-in-august/), [docs.grok.com MCP](https://docs.grok.com/build/agents-window/mcp), [docs.x.ai MCP](https://docs.x.ai/build/features/mcp-servers) |
| Windsurf docs now redirect to **Devin Desktop** (Devin Local agent). New paths `~/.config/devin/mcp_config.json`, `.devin/mcp_config.json`; still imports `~/.codeium/windsurf/mcp_config.json` | 2026 | Write the Devin file; keep Windsurf as a legacy target | [docs.devin.ai MCP](https://docs.devin.ai/desktop/cascade/mcp), [add-mcp README](https://github.com/neondatabase/add-mcp) |
| **Gemini CLI replaced by Antigravity CLI** (`agy`) for unpaid and Google One users. Antigravity uses `~/.gemini/config/mcp_config.json` and its own plugin system with a Gemini/Claude importer | June 18 | Two targets: `gemini-cli` (`~/.gemini/settings.json`) and `antigravity` | [geminicli.com notice](https://geminicli.com/docs/extensions/), [Antigravity plugins](https://www.antigravity.google/docs/cli/plugins) |
| **Smithery** acquired by Arcade (Aug); hosted connections, API, accounts, CLI and SDKs stopped. The public directory remains | Oct 31 | No `smithery.yaml`, no `npx @smithery/cli install` | [smithery.ai/future](https://smithery.ai/future), [arcade.dev blog](https://arcade.dev/blog/smithery-joins-arcade), [xmcp.dev](https://xmcp.dev/docs/discoverability/smithery) |
| **PulseMCP** paused submissions; says it will ingest the official registry when it reopens | 2026 | Covered by the official registry | [pulsemcp.com/submit](https://www.pulsemcp.com/submit) |
| **`docker/mcp-registry` archived** (read-only). Docker docs still point at it for contributions | Dec 16 | Docker catalog submission path is unclear; ship the OCI image with the MCP label anyway | GitHub API (`archived: true`), [Docker MCP Catalog docs](https://docs.docker.com/ai/mcp-catalog-and-toolkit/catalog/) |
| **Anthropic directory stopped accepting desktop extensions (MCPB).** Local servers must ship inside a plugin bundle | 2026 | MCPB is still useful for double-click install and as a registry package, not as a listing | [claude.com directory/publish](https://claude.com/docs/directory/publish) |
| **Agent Plugins 1.0** (Aug 6), now **1.1**: vendor-neutral plugin format | Aug | One portable plugin for Codex, ChatGPT desktop, VS Code, Copilot CLI | [agent-plugins.org spec](https://agent-plugins.org/specification), [GitHub changelog](https://github.blog/changelog/2026-08-12-agent-plugins-1-0-in-vs-code-copilot-cli-and-the-copilot-app) |
| **OpenAI apps are now submitted as plugins** to one "universal plugin directory" shared by ChatGPT and Codex; local MCP servers go through a desktop-only, skills-only path | 2026 | Submit as a desktop-only plugin, not as a ChatGPT app | [OpenAI plugin submission](https://developers.openai.com/apps-sdk/deploy/submission), [Package your plugin](https://developers.openai.com/plugins/build/plugins) |
| **VS Code "Local harness" (editor-format `mcp.json`) deprecated**, removal planned for Feb 2027. The portable Copilot format `~/.copilot/mcp-config.json` is shared by VS Code's Copilot harness and Copilot CLI | 2026 | Write `~/.copilot/mcp-config.json`; keep VS Code `mcp.json` until removal | [VS Code MCP configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration) |
| **Zed plans to deprecate MCP server extensions** in favour of the official MCP registry | 2026 | Do not build a Zed extension; registry + settings entry is enough | [Zed MCP extensions](https://zed.dev/docs/extensions/mcp-extensions) |
| **Goose** moved to the Agentic AI Foundation (`aaif-goose/goose`, docs at goose-docs.ai) | 2026 | Docs URLs changed; config and deeplink format unchanged | [goose-docs.ai extensions](https://goose-docs.ai/docs/getting-started/using-extensions) |
| `langchain-mcp-adapters` no longer actively maintained; MCP moved into `langchain[mcp]` | 2026 | Docs snippet only | [langchain-mcp-adapters](https://github.com/langchain-ai/langchain-mcp-adapters) |

---

## 2. The one server entry we register everywhere

Every client gets the same logical entry. Only the file format differs.

| Field | Value | Why |
|---|---|---|
| server key | `orbweave` | Matches `^[a-zA-Z0-9_-]+$` (Junie's rule, the strictest seen) |
| transport | stdio | Every client supports it; no token in config files; auto-starts the app in agent-only mode |
| command | absolute path of the stable launcher (`/opt/homebrew/bin/orbweave`, `~/.local/bin/orbweave`, `C:\Users\u\AppData\Local\Programs\Orbweave\orbweave.exe`, the npm or mise shim) | GUI hosts (Claude Desktop, VS Code or Cursor started from the Dock) get a minimal `PATH` on macOS, so a bare `orbweave` fails. Never write the versioned target (`/opt/homebrew/Cellar/orbweave/0.3.1/...`), because it breaks on upgrade |
| args | `["mcp"]` | |
| env | none by default | Profile/space selection is a tool argument, not config |
| timeouts | startup 20 s where the client has the knob (Codex `startup_timeout_sec`, Goose `timeout`) | First start may launch the app |

HTTP (`orbweave mcp --http`, 127.0.0.1 + bearer token) is offered only with `--transport http` for clients that cannot spawn processes, and the token is referenced through an env var where the client supports it (`bearer_token_env_var` in Codex, `${env:...}` in Cursor/VS Code, `{env:...}` in OpenCode), never written as a literal.

Copy-paste fallback for README and the skill, for any client not covered: `npx -y @pulkitxm/orbweave mcp` (stdio) or `uvx orbweave mcp`.

---

## 3. Registries and directories

### 3.1 Official MCP Registry (registry.modelcontextprotocol.io): the upstream

Still labelled "preview", but it is the source of truth for VS Code's gallery and `vscode:mcp/by-name/` links, GitHub's MCP registry, Devin Desktop registries (which must follow "the official MCP registry schema"), Zed (which is dropping its own extension type for it), PulseMCP (when it reopens) and add-mcp's `find`. It hosts metadata only; artifacts stay on npm, PyPI, crates.io, Docker Hub/GHCR and GitHub Releases.

**Namespace.** Two options, chosen by the auth method ([authentication](https://modelcontextprotocol.io/registry/authentication)):

- `io.github.pulkitxm/orbweave` via GitHub auth. In CI use `mcp-publisher login github-oidc` (no secret). Recommended: it matches `@pulkitxm/orbweave` and `github.com/pulkitxm/orbweave`.
- `page.pulkit/orbweave` via domain auth: a TXT record `v=MCPv1; k=ed25519; p=<base64 pubkey>` on the **apex** `pulkit.page` (not a `_mcp-auth` selector), or the same string served at `https://pulkit.page/.well-known/mcp-registry-auth` (200, no redirects, at most 4096 bytes, reachable from Google Cloud). Needs an Ed25519 key as a CI secret. On macOS use `openssl@3`, because LibreSSL lacks Ed25519.

The name is permanent in practice (it is also baked into `mcpName`, the PyPI/crates README marker and the OCI label), so pick once.

**Package types and ownership proofs** ([package types](https://modelcontextprotocol.io/registry/package-types)):

| `registryType` | Identifier | Ownership proof | Client run form |
|---|---|---|---|
| `npm` | `@pulkitxm/orbweave` | `"mcpName": "io.github.pulkitxm/orbweave"` in `package.json` | `npx -y @pulkitxm/orbweave mcp` (`runtimeHint: "npx"`) |
| `pypi` | `orbweave` | `<!-- mcp-name: io.github.pulkitxm/orbweave -->` in the README (the wheel's long description). Token must end at a boundary (newline, space, tag, `-->`) | `uvx orbweave mcp` (`runtimeHint: "uvx"`) |
| `cargo` | `orbweave` | `mcp-name: io.github.pulkitxm/orbweave` as **visible** README text. crates.io strips HTML comments, so the hidden form fails | `cargo install orbweave`, then `orbweave mcp` |
| `oci` | `docker.io/pulkitxm/orbweave:<ver>` (also `ghcr.io/...`) | `LABEL io.modelcontextprotocol.server.name="io.github.pulkitxm/orbweave"` | `docker run -i --rm pulkitxm/orbweave mcp` |
| `mcpb` | `https://github.com/pulkitxm/orbweave/releases/download/v<ver>/orbweave.mcpb` | URL must contain "mcp" (the `.mcpb` extension counts) and `fileSha256` is required; clients verify the hash | Host downloads, unpacks, runs `server/orbweave` |

**`server.json`** (schema `2025-12-11`; top-level fields are `$schema, name, title, description, version, repository, websiteUrl, icons, packages, remotes, _meta`; `description` max 100 chars):

```json
{
  "$schema": "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
  "name": "io.github.pulkitxm/orbweave",
  "title": "Orbweave",
  "description": "Agent-first desktop browser: drive real logged-in tabs, forms and recordings over MCP",
  "version": "0.1.0",
  "repository": { "url": "https://github.com/pulkitxm/orbweave", "source": "github" },
  "websiteUrl": "https://orbweave.pulkit.page",
  "packages": [
    {
      "registryType": "npm",
      "identifier": "@pulkitxm/orbweave",
      "version": "0.1.0",
      "runtimeHint": "npx",
      "transport": { "type": "stdio" },
      "packageArguments": [{ "type": "positional", "value": "mcp" }]
    },
    {
      "registryType": "pypi",
      "identifier": "orbweave",
      "version": "0.1.0",
      "runtimeHint": "uvx",
      "transport": { "type": "stdio" },
      "packageArguments": [{ "type": "positional", "value": "mcp" }]
    },
    {
      "registryType": "cargo",
      "identifier": "orbweave",
      "version": "0.1.0",
      "transport": { "type": "stdio" },
      "packageArguments": [{ "type": "positional", "value": "mcp" }]
    },
    {
      "registryType": "oci",
      "identifier": "docker.io/pulkitxm/orbweave:0.1.0",
      "transport": { "type": "stdio" },
      "packageArguments": [{ "type": "positional", "value": "mcp" }]
    },
    {
      "registryType": "mcpb",
      "identifier": "https://github.com/pulkitxm/orbweave/releases/download/v0.1.0/orbweave.mcpb",
      "fileSha256": "<sha256 of the .mcpb>",
      "transport": { "type": "stdio" }
    }
  ]
}
```

No `remotes` entry: there is no public hosted instance, and there should not be one (the value of the product is the user's local sessions).

**Publisher CLI** ([quickstart](https://modelcontextprotocol.io/registry/quickstart)): `brew install mcp-publisher` or the GitHub release tarball; commands `init`, `login {github|github-oidc|dns|http}`, `validate`, `publish`, `status`, `logout`. Verify: `curl "https://registry.modelcontextprotocol.io/v0.1/servers?search=io.github.pulkitxm/orbweave"`.

**CI** ([GitHub Actions guide](https://modelcontextprotocol.io/registry/github-actions)): a job with `permissions: id-token: write`, pinned `MCP_PUBLISHER_VERSION` (v1.8.1 in the docs) verified with `cosign verify-blob`, then `./mcp-publisher login github-oidc` and `./mcp-publisher publish`. It must run **after** npm, PyPI, crates.io, Docker Hub and the GitHub release (MCPB asset) are live, because the registry validates each package at publish time. Set `version` and every package version from the tag with `jq`. Never publish from `pull_request_target`.

### 3.2 Downstream directories and marketplaces

| Directory | How listing works (Dec 2026) | Action for us | Source |
|---|---|---|---|
| **GitHub MCP Registry** (github.com/mcp, about 1,455 servers) | Downstream consumer of the official registry; GitHub decides what to show. Install buttons target VS Code | Nothing beyond 3.1 | [GitHub blog](https://github.blog/ai-and-ml/generative-ai/how-to-find-install-and-manage-mcp-servers-with-the-github-mcp-registry/), [github.com/mcp](https://github.com/mcp) |
| **VS Code MCP gallery** ("MCP: Browse MCP Servers", `@type:mcp`, GitHub feed) | Fed from the GitHub/official registry | Nothing beyond 3.1; use `vscode:mcp/by-name/io.github.pulkitxm/orbweave` links | [VS Code MCP servers](https://code.visualstudio.com/docs/copilot/customization/mcp-servers), [VS Code MCP dev guide](https://code.visualstudio.com/api/extension-guides/ai/mcp) |
| **Devin Desktop** (Customize > MCPs > Available) | Lists servers from configured MCP registries (official schema); teams add registry URLs | Nothing beyond 3.1 | [docs.devin.ai](https://docs.devin.ai/desktop/cascade/mcp) |
| **Glama** (glama.ai/mcp/servers) | Indexes GitHub repos; "Add Server" button. Claim by committing `glama.json` (`$schema` plus `"maintainers": ["pulkitxm"]`; the schema URL `https://glama.ai/mcp/schemas/server.json` is from memory, verify), then running the claim flow. Scores license, quality, maintenance; builds a Dockerfile to introspect tools | Add `glama.json`, claim, configure the Docker build to run headless (`xvfb-run orbweave mcp`) | [What is glama.json](https://glama.ai/blog/2025-07-08-what-is-glamajson), [methodology](https://glama.ai/mcp/methodology) |
| **mcp.so** | Web form with repo URL; now paid ($69 standard, $99 boost), published without review | Optional, low value | [mcp.so/submit](https://mcp.so/submit) |
| **PulseMCP** | Paused; will ingest the official registry | Nothing | [pulsemcp.com/submit](https://www.pulsemcp.com/submit) |
| **Smithery** (now Arcade) | Directory survives; no documented submission; CLI/API gone | Nothing | [xmcp.dev](https://xmcp.dev/docs/discoverability/smithery) |
| **Docker MCP Catalog / Toolkit** (hub.docker.com/mcp) | Was a PR to `docker/mcp-registry` (Docker-built `mcp/orbweave` image or self-provided image, live in 24 h). Repo archived Dec 16, 2026; docs not yet updated | Publish `pulkitxm/orbweave` with the MCP label; watch for the replacement process; custom catalogs via `docker mcp catalog pull <oci-ref>` | [docker/mcp-registry](https://github.com/docker/mcp-registry), [Docker catalog docs](https://docs.docker.com/ai/mcp-catalog-and-toolkit/catalog/) |
| **Cline MCP Marketplace** | GitHub issue in `cline/mcp-marketplace` with repo URL, 400x400 PNG logo, reason; `llms-install.md` optional but helps Cline self-install; reviewers test that Cline can set it up from the README | Submit after v1; add `llms-install.md` that says "run `orbweave install-agent cline`" | [Cline marketplace blog](https://cline.bot/blog/introducing-the-mcp-marketplace-clines-new-app-store), [docs.cline.bot](https://docs.cline.bot/mcp/mcp-marketplace) |
| **Roo Code Marketplace** | In-app marketplace for MCPs and modes; installs into `mcp_settings.json` or `.roo/mcp.json`. Submission process not documented (repo `RooCodeInc/Roo-Code-Marketplace`, unverified) | Low priority | [Roo marketplace](https://docs.roocode.com/features/marketplace) |
| **Goose extensions directory** (goose-docs.ai/extensions) | Central directory; submission process not documented on the page (unverified: PR to the docs site in `aaif-goose/goose`) | Use the deeplink in README; PR later | [goose-docs.ai](https://goose-docs.ai/docs/getting-started/using-extensions) |
| **Zed extensions** (zed.dev/extensions?filter=context-servers) | `extension.toml` `[context_servers.<id>]` + Rust `context_server_command`, PR to `zed-industries/extensions`. Being deprecated for the registry | Skip | [Zed MCP extensions](https://zed.dev/docs/extensions/mcp-extensions) |
| **Kiro** MCP directory and **Powers** marketplace | "Share your server with the registry" from Kiro docs; Powers are a separate package format | Add-to-Kiro link now; evaluate a Power later | [kiro.dev MCP servers](https://kiro.dev/docs/mcp/servers/), [kiro.dev share](https://kiro.dev/docs/mcp/share/) |
| **Grok Build Marketplace** (cursor.com/marketplace) and community **cursor.directory** | Official plugins with one-click install; team marketplaces; submission not documented | cursor.directory listing; marketplace later | [docs.grok.com MCP](https://docs.grok.com/build/agents-window/mcp) |
| **Anthropic directory** (claude.ai/directory; also browsed as "Claude Marketplace") | Developer portal at claude.ai/directory/manage, paid plan required. Two kinds: **plugin bundle** (public GitHub repo) and **MCP connector** (remote URL). MCPB desktop extensions no longer accepted; local servers must be inside a plugin. Automated validation and security scan per version; listed plugins reach Claude Code as `orbweave@synced` | Submit the Claude plugin from `pulkitxm/agent-plugins` (section 5.2) after `claude plugin validate --profile directory --strict` passes | [Publish to the directory](https://claude.com/docs/directory/publish), [Claude Code publish](https://code.claude.com/docs/en/plugins/publish) |
| **OpenAI universal plugin directory** (ChatGPT + Codex) | Portal at platform.openai.com/plugins. Remote MCP must be public HTTPS with OAuth (no API keys, fixed bearer tokens or headers). Local MCP plugins go through "Submit desktop-only plugins" as **Skills only**. Plugins with lifecycle hooks are not eligible | Submit a skills-only, desktop-only plugin whose skill tells Codex to call the `orbweave` CLI and points at `install-agent` for the MCP entry | [OpenAI submission](https://developers.openai.com/apps-sdk/deploy/submission), [Package your plugin](https://developers.openai.com/plugins/build/plugins) |
| **Antigravity plugin marketplace** (`antigravity-plugins-official`, `antigravity-plugins-partners`) | Submission via `agy plugin validate` then the Marketplace process on the "Build plugins" page | `agy plugin install https://github.com/pulkitxm/agent-plugins` works without listing; partner listing later | [Antigravity plugins](https://www.antigravity.google/docs/cli/plugins) |
| **Gemini CLI extensions gallery** (geminicli.com/extensions/browse) | Repo with root `gemini-extension.json`; gallery indexing (historically the `gemini-cli-extension` GitHub topic; unverified for 2026) | Add `gemini-extension.json` to the plugin repo (5.6) and the topic | [Gemini extension reference](https://geminicli.com/docs/extensions/reference/) |
| **skills.sh** (Vercel `skills` CLI directory) | Any public repo with `skills/<skill>/SKILL.md` is installable with `npx skills add pulkitxm/agent-plugins`; directory ranks by installs | Nothing extra: the plugin repo layout already qualifies | [vercel-labs/skills](https://github.com/vercel-labs/skills), [Vercel changelog](https://vercel.com/changelog/introducing-skills-the-open-agent-skills-ecosystem) |

---

## 4. Agent Skills: one `SKILL.md`, about 50 agents

**Format** ([agentskills.io spec](https://agentskills.io/specification)): directory `orbweave/` with `SKILL.md` (YAML frontmatter + Markdown), optional `scripts/`, `references/`, `assets/`. Portable frontmatter: `name` (1 to 64 chars, `a-z0-9-`, no leading, trailing or double hyphen, **must equal the directory name**), `description` (1 to 1024 chars, says what and when), optional `license`, `compatibility` (max 500), `metadata` (string map), `allowed-tools` (experimental). Keep the body under 500 lines and move detail to `references/`. Validate with `skills-ref validate ./orbweave`.

Claude Code accepts extra fields (`when_to_use`, `disable-model-invocation`, `context: fork`, `hooks`, `paths`...), but claude.ai uploads and the Skills API reject anything beyond the six portable fields ([Claude Code skills](https://code.claude.com/docs/en/skills)). Ship only the portable six. Put the version in `metadata.version` so `install-agent` can detect stale copies.

```markdown
---
name: orbweave
description: Drive the user's real, logged-in desktop browser through the orbweave CLI or MCP tools. Use for any web task that needs the user's sessions, filling forms, reading pages as markdown, parallel tabs, downloads, or recording a demo. Skip for plain HTTP fetches of public pages.
license: MIT OR Apache-2.0
compatibility: Requires the orbweave app (macOS 14+, Windows 10+, Linux with WebKitGTK 4.1). Install with `brew install pulkitxm/tap/orbweave` or see https://orbweave.pulkit.page
metadata:
  version: "0.1.0"
  homepage: https://orbweave.pulkit.page
---
```

**Where skills are read** (from the Vercel `skills` CLI agent table, [docs/agents.md](https://github.com/vercel-labs/skills/blob/main/docs/agents.md), cross-checked with vendor docs):

| Path (global / project) | Read by |
|---|---|
| `~/.agents/skills/` / `.agents/skills/` | Amp, Antigravity CLI, Cline, Codex (and ChatGPT desktop), Cursor/Grok Build, Devin for Terminal, Droid, Gemini CLI, GitHub Copilot, Goose, Junie, Kilo Code, Kimi Code, Kiro CLI, OpenCode, OpenHands, Qwen Code, Roo Code, Warp, Windsurf, Zed and about 25 more |
| `~/.claude/skills/` / `.claude/skills/` | Claude Code (personal overrides project; plugin skills are namespaced `/<plugin>:<skill>`) |
| `~/.gemini/config/skills/` | Antigravity IDE |
| `~/.config/devin/skills/` / `.devin/skills/` | Devin Desktop (also reads `~/.agents/skills/` and legacy `.windsurf/skills/`) ([docs.devin.ai](https://docs.devin.ai/desktop/cascade/mcp)) |
| `~/.continue/skills/` / `.continue/skills/` | Continue |
| `~/.kiro/skills/` / `.kiro/skills/` | Kiro default agent (custom agents need `resources: ["skill://..."]`) |
| `~/.junie/skills/` / `.junie/skills/` | Junie (also offers to import `.claude/skills/`, `.codex/skills/`, `.cursor/skills/`) ([Junie skills](https://junie.jetbrains.com/docs/agent-skills.html)) |
| `~/.copilot/skills/` | Copilot CLI personal skills ([config dir reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference)) |
| `~/.config/agents/skills/`, `~/.config/amp/skills/` | Amp (search order: `~/.config/agents/skills`, `~/.agents/skills`, `~/.config/amp/skills`, `.agents/skills`, `.claude/skills`) ([Amp settings](https://ampcode.com/docs/cli/settings)) |
| `/etc/codex/skills`, `$REPO_ROOT/.agents/skills` | Codex admin and repo scopes ([Codex skills](https://learn.chatgpt.com/docs/build-skills)) |

So two writes (`~/.agents/skills/orbweave/` and `~/.claude/skills/orbweave/`) reach nearly everything; `install-agent` adds the five vendor-specific directories only when that client is detected. Codex also supports `agents/openai.yaml` next to `SKILL.md` for UI metadata and `dependencies.tools` (declaring the MCP server); add it, other agents ignore it.

Amp can bind MCP servers to a skill (sibling `mcp.json` or `mcpServers` in frontmatter) so tools load only when the skill activates ([Amp lazy MCP](https://ampcode.com/news/lazy-load-mcp-with-skills)). Our skill ships an `mcp.json` with the same entry for that reason; agents that do not know the convention ignore the file.

**AGENTS.md**: read by Codex, Copilot, Cursor/Grok, Amp, Zed, Devin, Junie, Warp and others. It is project instructions, not a distribution channel. `install-agent --scope project --instructions` may append a fenced block between `<!-- orbweave:begin -->` and `<!-- orbweave:end -->` markers (one line: "Use the `orbweave` skill / MCP server for browser tasks"). Off by default; skills are the better mechanism.

---

## 5. Plugin and extension formats

The cheapest way to cover all plugin systems is **one repo**, `pulkitxm/agent-plugins`, that is simultaneously a Claude Code marketplace, a Codex marketplace, a Copilot CLI marketplace, an Agent Plugins plugin, an Antigravity plugin, a Gemini CLI extension and a skills.sh source. It can later host edith, kimoyo, corvo and the rest of the family. Plugins do **not** bundle the browser binary (too large, per-platform, and claude.ai/Cowork refuse plugins with a top-level `bin/`); they reference the installed `orbweave` on `PATH` and their skill tells the agent how to install it if missing.

### 5.1 Repo layout

```text
agent-plugins/
├── .claude-plugin/
│   └── marketplace.json
├── .agents/
│   └── plugins/
│       └── marketplace.json
├── .github/
│   └── plugin/
│       └── marketplace.json
└── plugins/
    └── orbweave/
        ├── plugin.json
        ├── mcp.json
        ├── .claude-plugin/
        │   └── plugin.json
        ├── .mcp.json
        ├── gemini-extension.json
        ├── GEMINI.md
        ├── skills/
        │   └── orbweave/
        │       ├── SKILL.md
        │       ├── mcp.json
        │       ├── agents/
        │       │   └── openai.yaml
        │       └── references/
        └── README.md
```

`plugins/orbweave/skills/` is shared by every format. The browser repo's release job opens a PR here bumping versions, and the skill text is generated from the binary (`orbweave skill print`) so the two never drift.

### 5.2 Claude Code plugin + marketplace

Docs: [create a marketplace](https://code.claude.com/docs/en/plugin-marketplaces), [manifest reference](https://code.claude.com/docs/en/plugins-reference), [publish](https://code.claude.com/docs/en/plugins/publish).

- **Manifest** `.claude-plugin/plugin.json` (only `name` required; kebab-case; names starting `claude-`, `anthropic-` or containing `official` next to them are rejected):

```json
{
  "name": "orbweave",
  "displayName": "Orbweave",
  "version": "0.1.0",
  "description": "Agent-first desktop browser: skills and MCP tools for the user's real logged-in tabs",
  "author": { "name": "Pulkit", "url": "https://pulkit.page" },
  "homepage": "https://orbweave.pulkit.page",
  "repository": "https://github.com/pulkitxm/orbweave",
  "license": "MIT OR Apache-2.0",
  "keywords": ["browser", "mcp", "automation", "webview"]
}
```

- **MCP** `.mcp.json` at the plugin root (merged with any `mcpServers` in the manifest): `{"mcpServers": {"orbweave": {"command": "orbweave", "args": ["mcp"]}}}`. `${CLAUDE_PLUGIN_ROOT}` and `${CLAUDE_PLUGIN_DATA}` resolve in `command`, `args`, `env`. A plugin can also point `mcpServers` at a `.mcpb` path or https URL and Claude Code unpacks it, which is an option if we ever want zero-install.
- **Skills** in `skills/orbweave/SKILL.md`, invoked as `/orbweave:orbweave`. `commands/` still works but the docs say "Prefer `skills/` for new plugins". Slash commands we want (`/orbweave:demo`, `/orbweave:login`) are more skills with `disable-model-invocation: true`, which is a Claude-only field, so they live in a Claude-only `skills-claude/` directory listed in `"skills": ["./skills-claude/"]`.
- **Hooks** (optional) `hooks/hooks.json`, for example a `SessionStart` exec-form hook that runs `orbweave doctor --quiet --json` and prints install guidance when the binary is missing. Keep it out of the directory submission if review objects.
- **Marketplace** `.claude-plugin/marketplace.json` at the repo root:

```json
{
  "name": "pulkitxm",
  "description": "Tools by Pulkit",
  "owner": { "name": "Pulkit", "url": "https://pulkit.page" },
  "plugins": [
    { "name": "orbweave", "source": "./plugins/orbweave", "description": "Agent-first desktop browser" }
  ]
}
```

- **User install**: `claude plugin marketplace add pulkitxm/agent-plugins` then `claude plugin install orbweave@pulkitxm`, or one shot `claude plugin install orbweave --marketplace pulkitxm/agent-plugins` (v2.1.292+), or in a session `/plugin install orbweave --marketplace pulkitxm/agent-plugins`. Teams: `extraKnownMarketplaces` in settings. Auto-update is off by default per marketplace, so omit `version` in `plugin.json` (commit SHA becomes the version) or bump it every release.
- **Validate** in CI: `claude plugin validate --strict ./agent-plugins` and `claude plugin validate ./agent-plugins/plugins/orbweave --profile directory --strict`.
- **CLI hint**: a CLI may print `<claude-code-hint v="1" type="plugin" value="orbweave@claude-plugins-official" />` on stderr when `CLAUDECODE` or `CLAUDE_CODE_CHILD_SESSION` is set, and Claude Code shows a one-time install prompt. Only works for plugins in an **official** marketplace name, so it applies only if Anthropic ever lists us in `claude-plugins-official` ([CLI hints](https://code.claude.com/docs/en/plugins/cli-hints)). Implement it behind that condition; it is five lines.

### 5.3 Agent Plugins 1.1 (Codex, ChatGPT desktop, VS Code, Copilot CLI)

Spec: [agent-plugins.org/specification](https://agent-plugins.org/specification) (v1.1.0). Root `plugin.json` (closed schema; only `$schema` and `name` required; vendor data under `extensions` with reverse-DNS keys such as `com.openai`):

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.1.0/plugin.schema.json",
  "name": "orbweave",
  "version": "0.1.0",
  "description": "Agent-first desktop browser: skills and MCP tools for the user's real logged-in tabs",
  "homepage": "https://orbweave.pulkit.page",
  "repository": "https://github.com/pulkitxm/orbweave",
  "license": "MIT OR Apache-2.0"
}
```

Root `mcp.json`:

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.1.0/mcp.schema.json",
  "mcpServers": {
    "orbweave": { "type": "stdio", "command": "orbweave", "args": ["mcp"] }
  }
}
```

Rules that matter: `command` must be a bare executable name or a `./` plugin-relative path, with **no** placeholder expansion (`${PLUGIN_ROOT}` works only in `args`, `env`, `cwd`); remote servers must be HTTPS unless loopback. Skills discovered from `skills/`; hooks from `hooks.json` (events `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`). Copilot CLI gives a root Agent Plugins manifest precedence over `.claude-plugin/plugin.json` and also accepts `${CLAUDE_PLUGIN_ROOT}` as an alias ([Copilot CLI plugin reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-plugin-reference)), so the two manifests coexist safely.

### 5.4 Codex / ChatGPT desktop marketplace

[Package your plugin](https://developers.openai.com/plugins/build/plugins): marketplace at `$REPO_ROOT/.agents/plugins/marketplace.json` (or personal `~/.agents/plugins/marketplace.json`); each entry needs `name`, `source` (`{"source": "local", "path": "./plugins/orbweave"}`), `policy` (`installation`, `authentication`) and `category`. Users: `codex plugin marketplace add pulkitxm/agent-plugins`, then install from `/plugins` in Codex or the ChatGPT desktop app. `.codex-plugin/plugin.json` is only a fallback when `extensions.com.openai` is absent; we do not need it. Exact `policy` values were not shown in the fetched page (verify against the schema before shipping).

### 5.5 Copilot CLI plugins

`copilot plugin marketplace add pulkitxm/agent-plugins` then `copilot plugin install orbweave@pulkitxm`, or directly `copilot plugin install pulkitxm/agent-plugins:plugins/orbweave`. Marketplace file recommended at `.github/plugin/marketplace.json`; `.claude-plugin/marketplace.json` is also read, so the `.github/plugin/` copy is optional. Declarative install: `enabledPlugins` in `~/.copilot/settings.json` or `.github/copilot/settings.json` ([Copilot plugins](https://docs.github.com/en/copilot/concepts/agents/about-plugins)).

### 5.6 Antigravity CLI plugins and Gemini CLI extensions

- **Antigravity** ([plugins](https://www.antigravity.google/docs/cli/plugins)): manifest at `plugin.json` or `.antigravity-plugin/plugin.json`; installs to `~/.gemini/config/plugins/` (global) or `.agents/plugins/` (workspace). `agy plugin install https://github.com/pulkitxm/agent-plugins` (subdirectory support unverified; if missing, give the plugin its own repo or rely on `agy plugin import claude`, which converts installed Claude plugins). Bundled tools are namespaced `<plugin>_<server>`.
- **Gemini CLI** ([extension reference](https://geminicli.com/docs/extensions/reference/)): `gemini-extension.json` at the extension root, installed to `~/.gemini/extensions/` by `gemini extensions install https://github.com/pulkitxm/agent-plugins` (needs the manifest at the repo root; a subdirectory install is unverified, so a root-level copy may be needed). Skills in `skills/`, context in `GEMINI.md`, `${extensionPath}` variable:

```json
{
  "name": "orbweave",
  "version": "0.1.0",
  "description": "Agent-first desktop browser",
  "contextFileName": "GEMINI.md",
  "mcpServers": { "orbweave": { "command": "orbweave", "args": ["mcp"] } }
}
```

### 5.7 MCPB (Claude Desktop one-click, formerly `.dxt`)

Spec: [modelcontextprotocol/mcpb](https://github.com/modelcontextprotocol/mcpb) (`MANIFEST.md`, manifest_version `0.3`; `uv` type needs `0.4`). A zip with `manifest.json`. CLI: `npm install -g @anthropic-ai/mcpb`, `mcpb init`, `mcpb pack`, `mcpb sign`.

```json
{
  "manifest_version": "0.3",
  "name": "orbweave",
  "display_name": "Orbweave",
  "version": "0.1.0",
  "description": "Agent-first desktop browser",
  "author": { "name": "Pulkit", "url": "https://pulkit.page" },
  "homepage": "https://orbweave.pulkit.page",
  "server": {
    "type": "binary",
    "entry_point": "server/orbweave",
    "mcp_config": {
      "command": "${__dirname}/server/orbweave",
      "args": ["mcp"],
      "platform_overrides": {
        "win32": { "command": "${__dirname}/server/orbweave.exe" },
        "linux": { "command": "${__dirname}/server/orbweave-linux-x64" }
      }
    }
  },
  "compatibility": { "platforms": ["darwin", "win32", "linux"] },
  "tools_generated": true
}
```

`platform_overrides` is keyed by OS only, not arch, so ship a macOS **universal** binary, the Windows x64 binary (runs under emulation on arm64) and Linux x64; Linux Claude Desktop is beta and still needs system WebKitGTK. Better variant to evaluate: the bundled binary only runs `mcp` and, if the full app is not installed, offers to install it, which keeps the `.mcpb` small. Uses: double-click install in Claude Desktop, the registry `mcpb` package (a no-toolchain path for registry-aware clients), and a Claude Code plugin `mcpServers` URL. Not a directory listing anymore.

---

## 6. Per-client configuration reference

Paths are macOS/Linux first; Windows uses `%USERPROFILE%` for dot-dirs and `%APPDATA%` where noted. "CLI add" is the client's own non-interactive registration command, which `install-agent` prefers where listed (section 8.4).

### 6.1 Claude Code

- Files: user and local scopes in `~/.claude.json` (local is keyed under the project path), project scope `.mcp.json` (`mcpServers`). `CLAUDE_CONFIG_DIR` relocates. Precedence local > project > user, no field merge ([Claude Code MCP](https://code.claude.com/docs/en/mcp)).
- CLI add: `claude mcp add --scope user --transport stdio orbweave -- /opt/homebrew/bin/orbweave mcp`; JSON form `claude mcp add-json --scope user orbweave '{"type":"stdio","command":"/opt/homebrew/bin/orbweave","args":["mcp"]}'`; inspect `claude mcp get orbweave`, remove `claude mcp remove orbweave --scope user`.
- Skills: `~/.claude/skills/orbweave/SKILL.md`. Plugin route: 5.2.
- Do not hand-edit `~/.claude.json` while Claude Code runs; it is a large state file the app rewrites. Use the CLI.

### 6.2 Claude Desktop (and Cowork)

- File: `~/Library/Application Support/Claude/claude_desktop_config.json`; Windows `%APPDATA%\Claude\claude_desktop_config.json` (MSIX installs may read `%LOCALAPPDATA%\Packages\Claude_<id>\LocalCache\Roaming\Claude\claude_desktop_config.json`); Linux beta `~/.config/Claude/claude_desktop_config.json` (third-party sources). Shape `{"mcpServers": {"orbweave": {"command": "...", "args": ["mcp"]}}}`. Restart required ([MCP docs: connect local servers](https://modelcontextprotocol.io/docs/develop/connect-local-servers), [Playwright MCP client table](https://playwright.dev/mcp/clients/claude-desktop)).
- One-click: open `orbweave.mcpb`. Plugins from the Anthropic directory also reach Claude Desktop/Cowork; check [platform support](https://claude.com/docs/plugins/platform-support) for whether a plugin's local server runs there.

### 6.3 Codex CLI, Codex IDE extension and ChatGPT desktop

- File: `~/.codex/config.toml` (`CODEX_HOME` relocates), project `.codex/config.toml` for trusted projects. **Shared by the ChatGPT desktop app, Codex CLI and the IDE extension**, so one write covers all three ([Codex MCP](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)).

```toml
[mcp_servers.orbweave]
command = "/opt/homebrew/bin/orbweave"
args = ["mcp"]
startup_timeout_sec = 20
tool_timeout_sec = 120
enabled = true
```

- CLI add: `codex mcp add orbweave -- /opt/homebrew/bin/orbweave mcp`; `codex mcp list`; removal command not in the page (check `codex mcp --help`; else delete the table). HTTP: `url` + `bearer_token_env_var`.
- Skills `~/.agents/skills/`. Plugins 5.4.

### 6.4 Grok Build desktop (formerly Cursor)

- Files: `~/.cursor/mcp.json`, `.cursor/mcp.json`; shape `{"mcpServers": {"orbweave": {"command": "...", "args": ["mcp"]}}}`, optional `type`, `env`, `envFile`; interpolation `${env:NAME}`, `${userHome}`, `${workspaceFolder}`. Hosted cloud agents do not read `~/.cursor/mcp.json` ([docs.grok.com MCP](https://docs.grok.com/build/agents-window/mcp)).
- Deeplink: `cursor://anysphere.cursor-deeplink/mcp/install?name=orbweave&config=<urlencoded base64 of {"command":"orbweave","args":["mcp"]}>` ([install links](https://docs.grok.com/build/agents-window/mcp/install-links)). The `https://cursor.com/en/install-mcp?name=...&config=...` web wrapper existed before the rebrand; not confirmed in the new docs. Extensions can register servers with `vscode.cursor.mcp.registerServer()`.

### 6.5 Grok Build TUI

- File: `~/.grok/config.toml` (`GROK_HOME` relocates), project `.grok/config.toml` walked up to the git root; `[mcp_servers.orbweave]` with `command`, `args` (same shape as Codex; `tool_timeout_sec`). Also reads `.cursor/mcp.json`. CLI add: `grok mcp add orbweave -- <cmd> mcp` (`--scope project`), verify `grok mcp doctor` ([docs.x.ai](https://docs.x.ai/build/features/mcp-servers), [add-mcp](https://github.com/neondatabase/add-mcp)).

### 6.6 VS Code (Copilot Chat)

- Editor format: `.vscode/mcp.json` and the profile `mcp.json` (`~/Library/Application Support/Code/User/mcp.json`, `~/.config/Code/User/mcp.json`, `%APPDATA%\Code\User\mcp.json`; `Code - Insiders` for Insiders). Key `servers`, plus `inputs`:

```json
{ "servers": { "orbweave": { "type": "stdio", "command": "/opt/homebrew/bin/orbweave", "args": ["mcp"] } } }
```

- Portable Copilot format: `~/.copilot/mcp-config.json` (`COPILOT_HOME`), key `mcpServers`, `tools: ["*"]`; shared with Copilot CLI and the future-proof one, since the editor format's Local harness is deprecated for Feb 2027 ([VS Code MCP configuration](https://code.visualstudio.com/docs/agents/reference/mcp-configuration)).
- CLI add: `code --add-mcp '{"name":"orbweave","type":"stdio","command":"/opt/homebrew/bin/orbweave","args":["mcp"]}'` (`code-insiders` likewise).
- Deeplinks: `vscode:mcp/install?<encodeURIComponent(JSON with name)>`, `vscode-insiders:mcp/install?...`, by registry name `vscode:mcp/by-name/io.github.pulkitxm/orbweave`; for web pages wrap as `https://vscode.dev/redirect?url=<urlencoded vscode: URL>`. The link opens a review screen, it does not install silently ([VS Code MCP dev guide](https://code.visualstudio.com/api/extension-guides/ai/mcp)).
- `chat.mcp.discovery.enabled` imports Claude Desktop, Copilot CLI, Cursor and Windsurf configs, so even unconfigured VS Code may pick us up.

### 6.7 GitHub Copilot CLI and Copilot app

- File `~/.copilot/mcp-config.json` (`mcpServers`, `command`, `args`, `tools: ["*"]`); project `.mcp.json` or `.github/mcp.json` (project wins on name conflict; folder must be trusted). Skills `~/.copilot/skills/` and `.agents/skills/`. Plugins 5.5 ([config dir reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference)).

### 6.8 Copilot cloud agent (coding agent on GitHub)

- Repo Settings > Copilot > MCP servers, JSON with `mcpServers`, `type: "local"`, `command`, `args`, **`tools` required** (allowlist read-only tools or `["*"]`), secrets only from `COPILOT_MCP_*` Agents secrets. Dependencies via `.github/workflows/copilot-setup-steps.yml` with job `copilot-setup-steps` ([docs](https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/extend-coding-agent-with-mcp)).
- For us: the runner is Ubuntu, so setup steps would `apt-get install libwebkit2gtk-4.1-0 xvfb`, run `install.sh`, and the command becomes `xvfb-run -a orbweave mcp`. No user sessions exist there, so it is a CI/testing channel. `install-agent copilot-cloud --print` emits both files; nothing is written remotely.

### 6.9 Windsurf (legacy) and Devin Desktop / Devin CLI

- Devin: `~/.config/devin/mcp_config.json`, `.devin/mcp_config.json`, gitignored `.devin/mcp_config.local.json` (where `devin mcp add` writes by default). Shape `mcpServers` (same as Cursor). Skills `~/.config/devin/skills/` ([docs.devin.ai](https://docs.devin.ai/desktop/cascade/mcp), [add-mcp](https://github.com/neondatabase/add-mcp)).
- Windsurf legacy: `~/.codeium/windsurf/mcp_config.json` (`mcpServers`; remote uses `serverUrl`). Devin imports it by default, and Devin's entry wins on conflict. Write only the Devin file when Devin is present.

### 6.10 Zed

- `settings.json` (macOS `~/.config/zed/settings.json` per Zed's historical docs; add-mcp writes `~/Library/Application Support/Zed/settings.json`, so detect whichever exists; Linux `$XDG_CONFIG_HOME/zed/settings.json`; Windows `%APPDATA%\Zed\settings.json`), project `.zed/settings.json`. JSONC with comments. Key `context_servers`: `{"context_servers": {"orbweave": {"command": "/opt/homebrew/bin/orbweave", "args": ["mcp"], "env": {}}}}`; remote uses `url` + `headers` ([Zed MCP](https://zed.dev/docs/ai/mcp)). Zed also works as an ACP host for external agents, which then use their own MCP config.

### 6.11 Gemini CLI and Antigravity

- Gemini CLI: `~/.gemini/settings.json` or `.gemini/settings.json`, key `mcpServers` (`command`, `args`, `env`, `cwd`, `timeout`, `trust`). CLI add (unverified for 2026): `gemini mcp add -s user orbweave /opt/homebrew/bin/orbweave mcp` ([Gemini MCP docs](https://geminicli.com/docs/tools/mcp-server/)).
- Antigravity (IDE, app and `agy` CLI share it): `~/.gemini/config/mcp_config.json`, workspace `.agents/mcp_config.json` (per one docs page), key `mcpServers`. Skills: Antigravity IDE `~/.gemini/config/skills/`; CLI `~/.agents/skills/` (community reports conflict, see [dev.to](https://dev.to/gde/configuring-mcp-servers-and-skills-for-antigravity-cli-and-ide-2bh0)). Plugins 5.6.

### 6.12 Goose

- `~/.config/goose/config.yaml` (Windows path unverified: `%APPDATA%\Block\goose\config\config.yaml`):

```yaml
extensions:
  orbweave:
    name: Orbweave
    type: stdio
    cmd: /opt/homebrew/bin/orbweave
    args: [mcp]
    envs: {}
    enabled: true
    timeout: 300
```

- No non-interactive add (`goose configure` is interactive; `goose session --with-extension "orbweave mcp"` is per session). Deeplink: `goose://extension?cmd=orbweave&arg=mcp&id=orbweave&name=Orbweave&description=<urlenc>&timeout=300` (one `arg=` per argument, all URL-encoded) ([goose-docs.ai](https://goose-docs.ai/docs/getting-started/using-extensions), [deeplink generator](https://goose-docs.ai/deeplink-generator)).

### 6.13 Cline, Roo Code, Kilo Code

- Cline CLI: `~/.cline/data/settings/cline_mcp_settings.json` (`CLINE_MCP_SETTINGS_PATH`). Cline VS Code: `<VS Code user dir>/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json`. Shape `mcpServers` with `command`, `args`, `env`, `disabled`, `autoApprove`; remote `type: "streamableHttp"` ([Cline docs](https://docs.cline.bot/mcp/configuring-mcp-servers), [add-mcp](https://github.com/neondatabase/add-mcp)).
- Roo Code: global `mcp_settings.json` in the extension's globalStorage (unverified id `rooveterinaryinc.roo-cline`), project `.roo/mcp.json` (project wins); same shape ([Roo marketplace](https://docs.roocode.com/features/marketplace)).
- Kilo Code: `~/.config/kilo/kilo.json(c)`, project `kilo.json` ([add-mcp](https://github.com/neondatabase/add-mcp)).

### 6.14 Continue

- Drop-in file `.continue/mcpServers/orbweave.yaml` (also `~/.continue/mcpServers/`, unverified for global) with required metadata. Continue also accepts Claude/Cursor JSON files dropped in that directory. MCP works only in agent mode ([Continue MCP](https://docs.continue.dev/customize/deep-dives/mcp)).

```yaml
name: Orbweave
version: 0.1.0
schema: v1
mcpServers:
  - name: orbweave
    type: stdio
    command: /opt/homebrew/bin/orbweave
    args:
      - mcp
```

### 6.15 JetBrains AI Assistant and Junie

- Junie (CLI and IDE plugin): `~/.junie/mcp/mcp.json` (`JUNIE_HOME`; the IDE plugin always reads `~/.junie/mcp/mcp.json`), project `.junie/mcp/mcp.json`, key `mcpServers`. Skills `~/.junie/skills/` ([Junie MCP](https://junie.jetbrains.com/docs/junie-cli-mcp-configuration.html)).
- AI Assistant: Settings | Tools | AI Assistant | Model Context Protocol (MCP), JSON `mcpServers`, global or project, "Import from Claude" button (so writing Claude Desktop's file helps here). Storage file not documented; do not write it ([JetBrains MCP](https://www.jetbrains.com/help/ai-assistant/mcp.html)).

### 6.16 Kiro (IDE and CLI)

- `~/.kiro/settings/mcp.json`, `.kiro/settings/mcp.json` (merged, workspace wins), shape `mcpServers` with `command`, `args`, `env`, `disabled`, `autoApprove`, `disabledTools`. `${VAR}` expands only for approved env vars ([Kiro MCP config](https://kiro.dev/docs/mcp/configuration/)).
- One-click: `https://kiro.dev/launch/mcp/add?name=orbweave&config=<urlencoded JSON>`, badge `https://kiro.dev/images/add-to-kiro.svg` ([Kiro share](https://kiro.dev/docs/mcp/share/)).

### 6.17 Amp

- `~/.config/amp/settings.json(c)` (Windows `%USERPROFILE%\.config\amp\settings.json`), workspace `.amp/settings.json`; key `amp.mcpServers` (`command`, `args`, `env`; `url`, `headers`). Global servers need no approval; workspace servers do. Skills can carry their own `mcp.json` ([Amp settings](https://ampcode.com/docs/cli/settings), [Amp MCP manual](https://ampcode.com/manual/mcp.md)).

### 6.18 OpenCode

- Project `opencode.jsonc`/`opencode.json`, global `~/.config/opencode/opencode.jsonc` (path from add-mcp). V2 shape `mcp.servers.orbweave` with `type: "local"`, `command` as an **array**, `environment`, `disabled`; V1 files put servers directly under `mcp`. Preserve whichever shape the file already uses ([OpenCode MCP](https://opencode.ai/docs/mcp-servers/)).

```jsonc
{ "mcp": { "servers": { "orbweave": { "type": "local", "command": ["/opt/homebrew/bin/orbweave", "mcp"] } } } }
```

- CLI add: `opencode mcp add orbweave --global -- /opt/homebrew/bin/orbweave mcp`.

### 6.19 Warp

- `~/.warp/.mcp.json`, project `.warp/.mcp.json`, shape `mcpServers` (`command`, `args`, `env`, `working_directory`). **Warp also reads `~/.claude.json`, `.mcp.json`, `~/.codex/config.toml`, `~/.agents/.mcp.json` and `.agents/.mcp.json`**; third-party global servers auto-spawn only if the user enables it. Deeplink only `warp://settings/mcp` ([Warp MCP](https://docs.warp.dev/agent-platform/capabilities/mcp)).
- `~/.agents/.mcp.json` looks like an emerging cross-agent location; write it only when Warp is detected until more clients adopt it.

### 6.20 LM Studio

- `~/.lmstudio/mcp.json` (Windows `%USERPROFILE%\.lmstudio\mcp.json`), Cursor notation. Deeplink `lmstudio://add_mcp?name=orbweave&config=<base64 JSON>` (one docs page says `add-mcp`; test both), web wrapper `https://lmstudio.ai/install-mcp?name=...&config=...` ([LM Studio deeplink](https://lmstudio.ai/docs/app/mcp/deeplink)).

### 6.21 Long tail (from add-mcp's maintained table)

| Client | Global file | Project file |
|---|---|---|
| Factory Droid | `~/.factory/mcp.json` | `.factory/mcp.json` |
| Hermes Agent | `~/.hermes/config.yaml` (`mcp_servers`, `HERMES_HOME`) | none |
| OpenClaw | `~/.openclaw/openclaw.json` (`mcp.servers`, JSON5) | none |
| Kimi Code | `~/.kimi-code/mcp.json` | `.kimi-code/mcp.json` |
| Pi | `~/.pi/agent/mcp.json` | `.pi/mcp.json` |
| Mastra Code | `~/.mastracode/mcp.json` | `.mastracode/mcp.json` |
| fx | `~/.fx/mcp.json` | none |

Source: [neondatabase/add-mcp README](https://github.com/neondatabase/add-mcp) (pushed Dec 16, 2026). Supported in `install-agent` only on request (`--client hermes`), not in `--all`, until someone asks.

### 6.22 ChatGPT web (connectors / apps) and remote-only clients

Developer mode (Plus, Pro, Business, Enterprise, Edu, web) creates an app from a **public HTTPS** MCP URL (SSE or streaming HTTP, OAuth or none); local stdio and `127.0.0.1` are not supported ([OpenAI help](https://help.openai.com/en/articles/12584461-developer-mode-and-mcp-apps-in-chatgpt), [developer mode guide](https://developers.openai.com/api/docs/guides/developer-mode)). Exposing a user's logged-in browser through a tunnel is a security hazard. **Not a target.** ChatGPT desktop is covered through `~/.codex/config.toml` (6.3). The Docker headless image (`packaging-distribution.md` section 9) behind the user's own HTTPS + OAuth is the only sane remote story, and it is out of scope for v1.

---

## 7. One-click install links for README and the website

Generate all of them in CI from the same entry (`orbweave install-agent --links --json`), and serve them on `https://orbweave.pulkit.page/agents` with a copy button per client.

| Client | Link | Encoding |
|---|---|---|
| VS Code | `https://vscode.dev/redirect?url=vscode%3Amcp%2Fby-name%2Fio.github.pulkitxm%2Forbweave` (after registry publish) or `vscode:mcp/install?<urlenc JSON {name,type,command,args}>` | URL-encoded JSON |
| VS Code Insiders | same with `vscode-insiders:` | URL-encoded JSON |
| Grok Build (Cursor) | `cursor://anysphere.cursor-deeplink/mcp/install?name=orbweave&config=<urlenc(base64(JSON {command,args}))>` | base64 then URL-encode |
| Kiro | `https://kiro.dev/launch/mcp/add?name=orbweave&config=<urlenc JSON>` | URL-encoded JSON |
| Goose | `goose://extension?cmd=orbweave&arg=mcp&id=orbweave&name=Orbweave&description=...&timeout=300` | URL-encoded params |
| LM Studio | `lmstudio://add_mcp?name=orbweave&config=<base64 JSON>` | base64 |
| Claude Desktop | download link to `orbweave.mcpb` | file |
| Claude Code | `claude plugin install orbweave --marketplace pulkitxm/agent-plugins` | shell |
| Codex / ChatGPT desktop | `codex plugin marketplace add pulkitxm/agent-plugins` | shell |
| Copilot CLI | `copilot plugin install orbweave@pulkitxm` (after `copilot plugin marketplace add pulkitxm/agent-plugins`) | shell |
| Gemini CLI | `gemini extensions install https://github.com/pulkitxm/agent-plugins` | shell |
| Antigravity | `agy plugin install https://github.com/pulkitxm/agent-plugins` | shell |
| Any skills agent | `npx skills add pulkitxm/agent-plugins --skill orbweave -g` | shell |
| Everything at once | `orbweave install-agent --all` | shell |

A caveat for deeplinks: the command baked into a link must be portable, so links use bare `orbweave` (or `npx -y @pulkitxm/orbweave`), not the absolute path `install-agent` writes. Document that GUI hosts on macOS may need the absolute path, and that `install-agent` fixes it.

---

## 8. Design: `orbweave install-agent`

### 8.1 Goals

- One command registers the MCP server and installs the skill in every detected agent client, with no prompts by default when stdout is not a TTY.
- Idempotent: running it twice changes nothing; running it after an upgrade updates only what changed.
- Reversible: `--uninstall` removes exactly what it added, never the user's own edits.
- Safe: never corrupts a config. Parse, edit, re-serialize preserving comments and formatting, atomic replace, one backup.
- Agent-friendly: `--json` output, stable exit codes, `--dry-run` showing the diff, usable by an agent that just installed `orbweave`.
- Supersedes the `orbweave skills install --agent ...` idea in `packaging-distribution.md` section 8.6.

### 8.2 Interface

```text
orbweave install-agent [CLIENT...] [--all] [--scope user|project] [--dry-run] [--uninstall]
                     [--mcp-only | --skills-only] [--via auto|config|cli|plugin]
                     [--transport stdio|http] [--force] [--json] [--yes]
orbweave install-agent --list
orbweave install-agent --status
orbweave install-agent --print CLIENT
orbweave install-agent --links
```

| Flag | Meaning |
|---|---|
| `CLIENT...` | Explicit ids: `claude-code`, `claude-desktop`, `codex`, `cursor`, `grok`, `vscode`, `vscode-insiders`, `copilot`, `copilot-cloud`, `devin`, `windsurf`, `zed`, `gemini-cli`, `antigravity`, `goose`, `cline`, `cline-cli`, `roo`, `kilo`, `continue`, `junie`, `kiro`, `amp`, `opencode`, `warp`, `lmstudio`, `droid`, `hermes`, `openclaw` |
| `--all` | Every **detected** client (not every known one). With no ids and no `--all` on a TTY, show the detected list as a checklist; without a TTY, behave like `--status` and exit 2 |
| `--scope project` | Write the project files (`.mcp.json`, `.cursor/mcp.json`, `.vscode/mcp.json`, `.codex/config.toml`, `.agents/skills/`...) in the git root instead of user files; command written as bare `orbweave` so the file is portable for teammates |
| `--dry-run` | Do everything except write; print a unified diff per file (or JSON with `before`/`after`) |
| `--uninstall` | Reverse; combine with ids or `--all` |
| `--mcp-only`, `--skills-only` | Limit what is touched |
| `--via` | `auto` (default: client CLI where reliable, else file edit), `config` (always file edit), `cli` (only client CLIs), `plugin` (install our plugin through the client's plugin system instead of raw MCP + skill; for Claude Code, Codex, Copilot, Gemini, Antigravity) |
| `--transport http` | Register `http://127.0.0.1:<port>/mcp` with a token reference instead of stdio |
| `--force` | Overwrite an entry named `orbweave` that we did not write |
| `--json` | Machine-readable result |
| `--print CLIENT` | Print the snippet for manual paste (and the copilot-cloud JSON plus `copilot-setup-steps.yml`) |
| `--links` | Print the deeplinks of section 7 |
| `--status` / `--list` | Show detected clients, what is installed where, and whether it is current |

Exit codes: 0 all requested actions succeeded or were unchanged; 1 at least one client failed (others still applied); 2 usage error or nothing to do; 3 a config could not be parsed (left untouched).

Example output:

```text
client          action     what   path
claude-code     added      mcp    claude mcp add --scope user
claude-code     added      skill  ~/.claude/skills/orbweave
codex           unchanged  mcp    ~/.codex/config.toml
cursor          updated    mcp    ~/.cursor/mcp.json
vscode          added      mcp    code --add-mcp
copilot         added      mcp    ~/.copilot/mcp-config.json
(shared)        added      skill  ~/.agents/skills/orbweave
zed             skipped    mcp    ~/.config/zed/settings.json (entry "orbweave" edited by user; use --force)
goose           failed     mcp    ~/.config/goose/config.yaml (parse error at line 12; file untouched)
```

### 8.3 Detection

A client is detected if any of: its config file or config dir exists; its CLI is on `PATH` (`claude`, `codex`, `grok`, `code`, `copilot`, `devin`, `gemini`, `agy`, `goose`, `cline`, `kiro-cli`, `amp`, `opencode`, `junie`); its app bundle exists (macOS `/Applications/*.app` and `~/Applications`, via bundle id where known; Windows `%LOCALAPPDATA%\Programs\...` and the uninstall registry key; Linux `.desktop` files in `~/.local/share/applications`, `/usr/share/applications`, flatpak and snap exports). Env overrides are honoured: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`, `GROK_HOME`, `JUNIE_HOME`, `CLINE_MCP_SETTINGS_PATH`, `HERMES_HOME`, `XDG_CONFIG_HOME`. A client that is known but not detected is listed in `--status` as "not found" and never written by `--all`.

### 8.4 Write strategy per client

| Client | Strategy (`--via auto`) | Format | Notes |
|---|---|---|---|
| Claude Code | CLI: `claude mcp get` then `claude mcp add-json --scope user` (remove + add if different) | n/a | Avoid editing `~/.claude.json` concurrently with the app |
| Codex | File edit with a format-preserving TOML editor | TOML | `codex mcp add` lacks an "update" and a documented remove |
| Grok TUI | File edit | TOML | Same shape as Codex |
| VS Code | CLI `code --add-mcp` for add; file edit for update and remove | JSONC | `code` may be missing from `PATH` on macOS; fall back to the file |
| Everything else | File edit | JSON, JSONC, YAML | Own drop-in file where supported (Continue) |

File edit rules:

1. Resolve the file. If it does not exist, create it with the minimal document (`{"mcpServers": {}}` etc.) and parent dirs with user-only permissions where the client's own files are 0600.
2. Parse with a **format-preserving** parser: JSONC CST editing (dprint's `jsonc-parser` crate) for JSON/JSONC, `toml_edit` for TOML. YAML is the weak spot in Rust; for Goose and Hermes, edit with a YAML library and accept comment loss only after making the backup, and say so in the output. Everything else stays byte-identical outside our key.
3. If parsing fails, do not write; report `failed` with the parse error (exit 3).
4. Compute the desired entry. Compare with the existing entry at the client's key path (`mcpServers.orbweave`, `servers.orbweave`, `context_servers.orbweave`, `mcp_servers.orbweave`, `amp.mcpServers.orbweave`, `mcp.servers.orbweave` or `mcp.orbweave`, `extensions.orbweave`).
   - Absent: add.
   - Equal: `unchanged`.
   - Different and the state file says we wrote the previous value (hash match): update.
   - Different and not ours: `skipped` unless `--force`.
5. Backup the original once per file per run as `<file>.orbweave-backup` (keep only the latest), then write to a temp file in the same directory, `fsync`, and `rename` over the original (on Windows `ReplaceFileW` semantics via `std::fs::rename`, which replaces).
6. Record in the state file.

**State file**: `<data dir>/orbweave/agent-installs.json` (`~/Library/Application Support/Orbweave/`, `%APPDATA%\Orbweave\`, `$XDG_DATA_HOME/orbweave/`):

```json
{
  "version": 1,
  "entries": [
    { "client": "cursor", "kind": "mcp", "path": "~/.cursor/mcp.json", "key": "mcpServers.orbweave", "sha256": "...", "binary": "/opt/homebrew/bin/orbweave", "at": "2026-12-24T10:00:00Z" },
    { "client": "shared", "kind": "skill", "path": "~/.agents/skills/orbweave", "sha256": "...", "skill_version": "0.1.0" }
  ]
}
```

JSON configs cannot carry a comment marker, and the user hates comments in code anyway; the state file is the ownership record. Without a state file (fresh machine, deleted data dir), an entry equal to what we would write counts as ours.

**Skills**: the skill tree is embedded in the binary at build time (`include_dir`), generated from the same schemas as the MCP tools. Install by copying (not symlinking: Windows symlinks need privileges and some agents copy-on-read) into `~/.agents/skills/orbweave/` and `~/.claude/skills/orbweave/`, plus `~/.config/devin/skills/`, `~/.continue/skills/`, `~/.junie/skills/`, `~/.kiro/skills/`, `~/.gemini/config/skills/`, `~/.copilot/skills/` only when that client is detected and does not read `~/.agents/skills/`. A directory is ours if its `SKILL.md` has `metadata.homepage` equal to our homepage; replace it when `metadata.version` differs; never touch a same-named skill that is not ours without `--force`.

**Duplicates**: if `--via plugin` installed our plugin into a client, skip the raw MCP entry and skill for that client (otherwise the agent sees every tool twice), and `--status` warns when both exist.

**Binary path**: `std::env::current_exe()`, then map it to the stable launcher: if a `orbweave` on `PATH` canonicalizes to the same file, use that `PATH` entry (for example `/opt/homebrew/bin/orbweave` instead of the Cellar path); detect npm, mise and nix shims and prefer the shim; on Windows prefer the console exe in the install dir. `--scope project` always writes bare `orbweave`.

### 8.5 Uninstall

`orbweave install-agent --uninstall --all` walks the state file (not detection) and, for each entry whose current value still hashes to what we wrote, removes it (same atomic rules); for changed entries it reports `kept (modified by user)` unless `--force`. Skills directories are removed only if ours. Plugin installs are removed through the client CLI (`claude plugin uninstall orbweave@pulkitxm`, `copilot plugin uninstall`, `gemini extensions uninstall orbweave`, `agy plugin uninstall orbweave`). Empty containers we created (`{"mcpServers": {}}` in a file we created) are deleted. The app's own uninstall flow (`orbweave uninstall`, the Windows uninstaller, the Homebrew `zap` stanza) calls this first.

### 8.6 Who calls it

- Package manager post-install messages (Homebrew cask `caveats`, winget/choco/scoop notes, npm and PyPI post-install text, install.sh last line): "Connect your AI agents: `orbweave install-agent --all`". Package managers never run it themselves: writing into a user's agent configs from a package hook is surprising and is blocked or frowned upon by most of them.
- First launch of the GUI: a one-time onboarding card listing detected agents with a "Connect" button that runs the same code path, with a dry-run preview.
- The skill itself (for agents that found the skill through skills.sh or a plugin): "If the `orbweave` MCP tools are missing, run `orbweave install-agent <your client> --json`."
- `llms-install.md` (Cline marketplace) and the website's `/agents` page.

### 8.7 Module sketch (Rust)

Data-driven, one table of clients, no per-client code beyond the table except for the CLI strategies.

```rust
pub enum Format { Json, Jsonc, Toml, Yaml, ContinueYamlFile }

pub enum Shape {
    McpServers,
    VsCodeServers,
    ZedContextServers,
    CodexToml,
    AmpSettings,
    OpenCode,
    Goose,
    CopilotPortable,
}

pub struct ClientDef {
    pub id: &'static str,
    pub display: &'static str,
    pub detect: Detect,
    pub user_file: PathSpec,
    pub project_file: Option<PathSpec>,
    pub format: Format,
    pub shape: Shape,
    pub skills_dir: Option<PathSpec>,
    pub cli: Option<CliStrategy>,
    pub plugin: Option<PluginStrategy>,
}

pub struct ServerSpec {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub startup_timeout_sec: u32,
}

pub enum Outcome { Added, Updated, Unchanged, Removed, Skipped(String), Failed(String) }

pub fn plan(clients: &[&ClientDef], spec: &ServerSpec, opts: &Options) -> Vec<Step>;
pub fn apply(steps: &[Step], state: &mut StateFile, dry_run: bool) -> Vec<Report>;
```

`Shape::render(spec) -> serde_json::Value` produces the per-client entry (for example `Shape::OpenCode` renders `{"type":"local","command":[cmd,"mcp"]}`, `Shape::CopilotPortable` adds `"tools":["*"]`, `Shape::Goose` renders `cmd`, `args`, `envs`, `timeout`). The editors (`jsonc-parser`, `toml_edit`, YAML) implement one trait `ConfigDoc { get(key_path), set(key_path, value), remove(key_path), to_string() }`. Dependencies: `jsonc-parser`, `toml_edit`, a YAML crate, `include_dir`, `sha2`; all well maintained. If dependency count matters more, put `install-agent` behind a cargo feature that the release build enables.

**Tests**: golden-file tests per client with a temp `HOME` (fixtures include comments, trailing commas, CRLF line endings, an existing user entry, a foreign `orbweave` entry, an unparsable file); property test that add then uninstall restores the file byte-for-byte when we created no file; Windows path tests in CI. Run them in the normal test job; nothing here needs a release build.

### 8.8 Prior art

- `npx add-mcp` (Neon, 345 stars, active): detects 28 agents, writes project or global configs, `--all`, `remove`, `sync`, `find` against the registry; its per-agent table was the main cross-check for section 6 ([add-mcp](https://github.com/neondatabase/add-mcp)). Our command is the same idea specialised to one server plus the skill, in Rust, with ownership tracking.
- `npx skills add` (Vercel): skills to about 75 agents ([vercel-labs/skills](https://github.com/vercel-labs/skills)).
- JetBrains "Clients Auto-Configuration" for its IDE MCP server ([JetBrains MCP](https://www.jetbrains.com/help/ai-assistant/mcp.html)).
- Warp's `/agent-add-mcp` skill writes Warp's own files from inside the agent ([Warp MCP](https://docs.warp.dev/agent-platform/capabilities/mcp)).

---

## 9. Frameworks and SDKs (developers building their own agents)

No wrapper packages are needed: every framework now speaks MCP. The docs site gets one snippet per framework, all pointing at `orbweave mcp` (stdio) or `orbweave mcp --http` with `<NAME>_TOKEN`.

| Framework | Snippet | Source |
|---|---|---|
| OpenAI Agents SDK (Python) | `MCPServerStdio(name="orbweave", params={"command": "orbweave", "args": ["mcp"]}, client_session_timeout_seconds=30)`; HTTP via `MCPServerStreamableHttp(params={"url": "http://127.0.0.1:<port>/mcp", "headers": {"Authorization": f"Bearer {token}"}})`. `HostedMCPTool` needs a public URL, so not applicable | [Agents SDK MCP](https://openai.github.io/openai-agents-python/mcp/) |
| Vercel AI SDK | `createMCPClient({ transport: new StdioMCPTransport({ command: "orbweave", args: ["mcp"] }) })` from `@ai-sdk/mcp` and `@ai-sdk/mcp/mcp-stdio`, then `await client.tools()`; HTTP with `transport: { type: "http", url, headers }` | [AI SDK MCP tools](https://ai-sdk.dev/docs/ai-sdk-core/mcp-tools) |
| LangChain / LangGraph | `MultiServerMCPClient({"orbweave": {"command": "orbweave", "args": ["mcp"], "transport": "stdio"}})`, `await client.get_tools()`; package moving into `langchain[mcp]` | [langchain-mcp-adapters](https://github.com/langchain-ai/langchain-mcp-adapters) |
| LlamaIndex | `McpToolSpec(client=BasicMCPClient("orbweave", args=["mcp"])).to_tool_list_async()` from `llama-index-tools-mcp` (not re-verified this session) | [LlamaIndex MCP tools](https://docs.llamaindex.ai/en/stable/api_reference/tools/mcp/) |
| Claude Agent SDK / Messages API | Agent SDK takes the same `mcpServers` stdio map as Claude Code; the Messages API MCP connector needs a remote URL, so not applicable | [Claude Code MCP](https://code.claude.com/docs/en/mcp) |

---

## 10. Release pipeline additions

In the order the release job runs them (after the binary artifacts in `packaging-distribution.md` section 12):

1. Publish npm (with `mcpName`), PyPI (README `mcp-name` comment), crates.io (visible `mcp-name:` line), Docker Hub + GHCR image (MCP label), GitHub Release assets including `orbweave.mcpb` (packed with `mcpb pack`, SHA-256 computed).
2. Render `server.json` from a template with the tag version and the MCPB hash; `mcp-publisher validate`; `mcp-publisher login github-oidc`; `mcp-publisher publish`.
3. Open a PR on `pulkitxm/agent-plugins` that regenerates `plugins/orbweave/skills/` from `orbweave skill print --out` and bumps versions in `plugin.json`, `.claude-plugin/plugin.json`, `gemini-extension.json`; its CI runs `claude plugin validate --strict`, `copilot` and `agy plugin validate --strict` where available, and `skills-ref validate`.
4. Regenerate the `/agents` page and README badges from `orbweave install-agent --links --json`.
5. Directory submissions are one-time manual steps, then auto-updated: Anthropic directory tracks a branch, the OpenAI portal needs a new ZIP per version (check), Cline/Glama/Kiro/Goose/cursor.directory are listings that point at the repo.

### Channel checklist

| # | Channel | Type | Effort | Priority |
|---|---|---|---|---|
| 1 | Official MCP Registry `io.github.pulkitxm/orbweave` | registry | S | P0 |
| 2 | `install-agent` (25 clients) | CLI | L | P0 |
| 3 | Skill in `~/.agents/skills` + `~/.claude/skills` | skill | S | P0 |
| 4 | `pulkitxm/agent-plugins`: Claude marketplace | plugin | S | P0 |
| 5 | Same repo: Agent Plugins manifest (Codex, ChatGPT desktop, VS Code, Copilot) | plugin | S | P0 |
| 6 | MCPB on GitHub Releases | bundle | M | P1 |
| 7 | Same repo: Gemini extension, Antigravity plugin | plugin | S | P1 |
| 8 | Install links page and README badges (VS Code, Grok Build, Kiro, Goose, LM Studio) | links | S | P1 |
| 9 | Anthropic directory (plugin bundle) | directory | M (review) | P1 |
| 10 | OpenAI universal plugin directory (desktop-only, skills only) | directory | M (review) | P1 |
| 11 | Glama claim (`glama.json` + headless Docker build) | directory | S | P1 |
| 12 | Cline marketplace issue + `llms-install.md` | directory | S | P2 |
| 13 | skills.sh (automatic once the repo is public) | directory | none | P2 |
| 14 | Kiro directory / Power, Goose directory, cursor.directory, Grok Build marketplace | directory | S each | P2 |
| 15 | Docker MCP Catalog (when the process reopens) | directory | M | P2 |
| 16 | Copilot cloud agent `--print` template | template | S | P2 |
| 17 | `claude-code-hint` emission (only if listed in an official Anthropic marketplace) | hint | S | P3 |
| 18 | mcp.so paid listing | directory | S + $69 | P3 |
| n/a | Smithery, PulseMCP, Zed extension, ChatGPT web connector | | | skip |

---

## 11. Open questions and unverified items

- Exact `policy` and `category` values for the Codex marketplace entry, and whether the OpenAI desktop-only path accepts a plugin whose skill depends on a locally installed binary.
- Whether `agy plugin install` and `gemini extensions install` accept a subdirectory of a multi-plugin repo. If not, mirror `plugins/orbweave` to its own repo `pulkitxm/orbweave-agent`.
- Whether the Anthropic directory review accepts a plugin whose MCP server needs a separately installed native app (the skill must explain the install clearly; a `SessionStart` hook that checks for the binary may help or hurt review).
- What replaces `docker/mcp-registry` for Docker MCP Catalog submissions.
- Grok Build marketplace submission and whether the `cursor.com/en/install-mcp` web link survived the rebrand.
- Codex `codex mcp remove` and Gemini CLI `gemini mcp add` flags in their December 2026 versions; `install-agent` uses file edits for both regardless.
- Goose on Windows config path; Roo Code globalStorage id; Zed's macOS settings path (`~/.config/zed` vs `~/Library/Application Support/Zed`): detect both.
- Antigravity CLI skills directory (docs say `~/.gemini/antigravity-cli/skills/` in one place, community reports `~/.gemini/config/skills/`; the Vercel table uses `~/.agents/skills/` for the CLI). Write `~/.agents/skills` and verify with `/skills`.
- MCP Registry is still "preview" and warns of possible data resets; re-run publish in each release so a reset self-heals.

---

## 12. Sources

Official MCP and registry:
- https://modelcontextprotocol.io/registry/quickstart
- https://modelcontextprotocol.io/registry/package-types
- https://modelcontextprotocol.io/registry/authentication
- https://modelcontextprotocol.io/registry/github-actions
- https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json
- https://github.com/modelcontextprotocol/mcpb and https://github.com/modelcontextprotocol/mcpb/blob/main/MANIFEST.md
- https://modelcontextprotocol.io/docs/develop/connect-local-servers

Anthropic:
- https://code.claude.com/docs/en/mcp
- https://code.claude.com/docs/en/skills
- https://code.claude.com/docs/en/plugin-marketplaces
- https://code.claude.com/docs/en/plugins-reference
- https://code.claude.com/docs/en/plugins/publish
- https://code.claude.com/docs/en/plugins/cli-hints
- https://claude.com/docs/directory/publish

OpenAI:
- https://learn.chatgpt.com/docs/extend/mcp?surface=cli
- https://learn.chatgpt.com/docs/build-skills
- https://developers.openai.com/plugins/build/plugins
- https://developers.openai.com/apps-sdk/deploy/submission
- https://help.openai.com/en/articles/12584461-developer-mode-and-mcp-apps-in-chatgpt
- https://openai.github.io/openai-agents-python/mcp/

Standards:
- https://agentskills.io/specification
- https://agent-plugins.org/ and https://agent-plugins.org/specification
- https://github.blog/changelog/2026-08-12-agent-plugins-1-0-in-vs-code-copilot-cli-and-the-copilot-app
- https://vercel.com/changelog/introducing-agent-plugins-1-0-0

Microsoft / GitHub:
- https://code.visualstudio.com/docs/agents/reference/mcp-configuration
- https://code.visualstudio.com/docs/copilot/customization/mcp-servers
- https://code.visualstudio.com/api/extension-guides/ai/mcp
- https://code.visualstudio.com/docs/agent-customization/agent-skills
- https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-plugin-reference
- https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference
- https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/extend-coding-agent-with-mcp
- https://github.com/mcp
- https://github.blog/ai-and-ml/generative-ai/how-to-find-install-and-manage-mcp-servers-with-the-github-mcp-registry/

Google:
- https://geminicli.com/docs/extensions/ and https://geminicli.com/docs/extensions/reference/
- https://www.antigravity.google/docs/cli/plugins
- https://dev.to/gde/configuring-mcp-servers-and-skills-for-antigravity-cli-and-ide-2bh0

Grok Build (Cursor), Devin (Windsurf):
- https://docs.grok.com/build/agents-window/mcp
- https://docs.grok.com/build/agents-window/mcp/install-links
- https://docs.x.ai/build/features/mcp-servers
- https://the-decoder.com/spacexsi-absorbs-cursor-into-grok-build-retiring-the-brand-it-bought-for-60-billion-in-august/
- https://techstartups.com/2026/11/30/cursor-rebrands-as-grok-build-following-spacex-acquisition-unveils-3-10x-faster-ai-coding-platform-to-challenge-claude-code-and-codex/
- https://docs.devin.ai/desktop/cascade/mcp

Other clients:
- https://zed.dev/docs/ai/mcp and https://zed.dev/docs/extensions/mcp-extensions
- https://goose-docs.ai/docs/getting-started/using-extensions and https://goose-docs.ai/deeplink-generator
- https://docs.cline.bot/mcp/configuring-mcp-servers and https://cline.bot/blog/introducing-the-mcp-marketplace-clines-new-app-store
- https://docs.roocode.com/features/marketplace
- https://docs.continue.dev/customize/deep-dives/mcp
- https://www.jetbrains.com/help/ai-assistant/mcp.html
- https://junie.jetbrains.com/docs/junie-cli-mcp-configuration.html and https://junie.jetbrains.com/docs/agent-skills.html
- https://kiro.dev/docs/mcp/configuration/ and https://kiro.dev/docs/mcp/share/
- https://ampcode.com/docs/cli/settings, https://ampcode.com/manual/mcp.md, https://ampcode.com/news/lazy-load-mcp-with-skills
- https://opencode.ai/docs/mcp-servers/
- https://docs.warp.dev/agent-platform/capabilities/mcp
- https://lmstudio.ai/docs/app/mcp/deeplink
- https://playwright.dev/mcp/clients/claude-desktop

Directories:
- https://glama.ai/blog/2025-07-08-what-is-glamajson and https://glama.ai/mcp/methodology
- https://mcp.so/submit
- https://www.pulsemcp.com/submit
- https://smithery.ai/future, https://arcade.dev/blog/smithery-joins-arcade, https://xmcp.dev/docs/discoverability/smithery
- https://github.com/docker/mcp-registry and https://docs.docker.com/ai/mcp-catalog-and-toolkit/catalog/

Cross-agent tools:
- https://github.com/neondatabase/add-mcp
- https://github.com/vercel-labs/skills and https://github.com/vercel-labs/skills/blob/main/docs/agents.md

Frameworks:
- https://ai-sdk.dev/docs/ai-sdk-core/mcp-tools
- https://github.com/langchain-ai/langchain-mcp-adapters
- https://docs.llamaindex.ai/en/stable/api_reference/tools/mcp/

---

## Verification notes

Adversarial check run on 2026-12-24 against vendor docs (WebFetch), the GitHub API and web search. Nothing was compiled. Labels: **CONFIRMED** (matches a primary source), **WRONG** (correction given), **UNVERIFIED** (no primary source found), **RISK** (claim is true but the design built on it has a problem).

### Section 1 (what changed in 2026)

- CONFIRMED: Cursor renamed Grok Build on Nov 30, 2026 after SpaceX closed the acquisition on Aug 14. Desktop keeps `~/.cursor/mcp.json`, `.cursor/mcp.json` and `cursor://anysphere.cursor-deeplink/mcp/install?name=...&config=...` (JSON, base64, then URL-encode). `docs.x.ai/build/...` now 301-redirects to `docs.grok.com/build/...`; update the link in 1 and 6.5 to https://docs.grok.com/build/features/mcp-servers.
- CONFIRMED: Devin Desktop paths `~/.config/devin/mcp_config.json`, `.devin/mcp_config.json`, `.devin/mcp_config.local.json`. Addition: on Windows the user file is `%APPDATA%\devin\mcp_config.json` (Devin CLI config reference). The Windsurf import, "Devin wins on conflict" and "`devin mcp add` writes the local file by default" come from the add-mcp README, not from Devin's own pages: treat as UNVERIFIED against the vendor.
- CONFIRMED with nuance: geminicli.com says "Unpaid tier and Google One users: Gemini CLI was replaced by Antigravity CLI on June 18th, 2026". Google's blog says Gemini CLI stays usable with paid Gemini API and Enterprise keys, so keeping a `gemini-cli` target is right. The TL;DR wording "for free users" is slightly too narrow: Google One subscribers are included.
- CONFIRMED: Smithery shut down hosted connections, API, accounts and keys on Oct 31, 2026, and the directory remains as part of Arcade. Sources disagree on whether the CLI was "deprecated" or fully stopped; either way do not depend on it.
- CONFIRMED: PulseMCP: "We are not accepting new MCP server or client submissions right now", and it recommends publishing to the official registry first.
- CONFIRMED: `docker/mcp-registry` is `archived: true` (GitHub API). The Dec 16 date is inferred from `pushed_at` (2026-12-16T05:08Z); the last commit is from Nov 19 and GitHub does not expose the exact archive date. No replacement process found by search, and Docker's catalog docs still say "submit a PR". UNVERIFIED: the replacement.
- CONFIRMED: Anthropic directory: "the directory no longer accepts local MCP servers packaged as desktop extensions (MCPB). To distribute a local MCP server through the directory, include it in a plugin bundle." Plans allowed to submit: Pro, Max, Ultra, Team, Enterprise (no free accounts).
- CONFIRMED with correction on wording: the backing group for Agent Plugins is confirmed by Google's developer blog and the GitHub changelog (Amazon/AWS, Cursor/Anysphere, Microsoft, OpenAI, Vercel; Google joined as a core maintainer the same day). The spec text itself names no vendors. The spec is v1.1.0. Kiro is also listed as a compatible client.
- CONFIRMED: OpenAI submission page: upload a ZIP at platform.openai.com/plugins; listed "in ChatGPT and Codex"; remote servers need a stable public HTTPS URL, no API keys, fixed bearer tokens or non-empty headers; local MCP or desktop execution go through the desktop-only path with "Skills only"; lifecycle hooks are not eligible. WRONG (minor): the page says "the plugin directory", not "universal plugin directory".
- CONFIRMED: VS Code: the Local harness "is deprecated and will be removed in February 2027"; `.vscode/mcp.json` and profile `mcp.json` (`servers` key) belong to it; `~/.copilot/mcp-config.json` (`$COPILOT_HOME`) uses `mcpServers` and `tools`.
- CONFIRMED: Zed: "We plan to deprecate MCP server extensions in favor of the official MCP registry."
- CONFIRMED: Goose repo is now `aaif-goose/goose` (`block/goose` redirects).
- WRONG (understated): `langchain-ai/langchain-mcp-adapters` is **archived** (GitHub API), not just unmaintained. See section 9 below for the new API.
- MISSING: **Roo Code was shut down.** `RooCodeInc/Roo-Code` is archived (GitHub API, last push 2026-05-15); third-party coverage says the extension, Cloud and Router were shut down on May 15, 2026 in favour of Roomote. Drop Roo Code from the directory table (3.2), 6.13, the `install-agent` client list (`roo`) and the checklist, or keep it only as a legacy file target for frozen installs. `RooCodeInc/Roo-Code-Marketplace` returns 404.
- MISSING: `neondatabase/add-mcp` now redirects to **`neon-solutions/add-mcp`** (345 stars, pushed 2026-12-16). Update links in 6.x, 6.21 and 8.8.

### Section 2 and 3.1 (MCP Registry)

- CONFIRMED: namespaces (`io.github.<user>/*` for GitHub auth, reverse-DNS `page.pulkit/*` for domain auth), DNS TXT on the **apex** with `v=MCPv1; k=ed25519; p=...`, the HTTP file at `/.well-known/mcp-registry-auth`, and the OpenSSL 3 vs LibreSSL note.
- WRONG (incomplete): domain auth is not Ed25519 only. `k=ecdsap384` (ECDSA P-384, works on LibreSSL) and Google KMS keys are also supported.
- UNVERIFIED: the HTTP-auth details "200, no redirects, at most 4096 bytes, reachable from Google Cloud" were not found in the current `authentication.mdx`.
- CONFIRMED: package types `npm` (`mcpName`), `pypi` (`mcp-name:` with the boundary rule), `cargo` (crates.io only, visible `mcp-name:` text because crates.io strips HTML comments, no `runtimeHint`), `oci` (`io.modelcontextprotocol.server.name` label), `mcpb` (URL must contain "mcp", `fileSha256` required; the registry does not check the hash, clients do). Validators for all of these exist in `internal/validators/registries/` in `modelcontextprotocol/registry`. `nuget` also exists (not relevant to us).
- CONFIRMED: schema `2025-12-11` exists; `description` maxLength 100; required package fields are `registryType`, `identifier`, `transport`; positional arguments take `value`. The 89-character description in the example fits.
- WRONG: the GitHub Actions guide now pins `MCP_PUBLISHER_VERSION: v1.8.28`, not v1.8.1, and the latest registry release is `v1.8.41`. Pin a current version and verify it with `cosign verify-blob` as the guide shows.
- CONFIRMED: `brew install mcp-publisher`; subcommands include `login`, `logout`, `status`; verification URL `https://registry.modelcontextprotocol.io/v0.1/servers?search=...`; the "preview, data resets may occur" warning; the `pull_request_target` warning.

### Section 3.2 (directories)

- UNVERIFIED: "GitHub MCP Registry about 1,455 servers". The only recent count found was a third-party figure of 771 (Nov 8, 2026). Drop the number.
- CONFIRMED: VS Code links `vscode:mcp/install?<encodeURIComponent(JSON with name)>`, `vscode:mcp/by-name/<registry name>`, `vscode-insiders:` variants, `https://vscode.dev/redirect?url=...`, and that links open a review page and never install silently.
- CONFIRMED: Devin Desktop registries: "Custom registries must follow the official MCP registry schema"; union of all configured registries.
- CONFIRMED: `glama.json` with `"$schema": "https://glama.ai/mcp/schemas/server.json"` and `"maintainers": [...]`; re-run the Claim flow after adding it. Remove the "from memory, verify" caveat. Note: personal-account repos can also claim through GitHub auth without the file.
- CONFIRMED: mcp.so is paid only: Standard $69 (published without review), Launch Boost $99.
- CONFIRMED: Cline submission = GitHub issue (template `mcp-server-submission.yml`) in `cline/mcp-marketplace` with repo URL, 400x400 PNG and reason; optional `llms-install.md`; test that Cline can install from README. RISK: that repo's last push is 2025-06-24, so check whether the issue queue is still processed before investing.
- CONFIRMED: Kiro links `https://kiro.dev/launch/mcp/add?name=...&config=<URL-encoded JSON>` and badge `https://kiro.dev/images/add-to-kiro.svg`. Addition: directory submission is at `https://kiro.dev/registry/submit/?type=mcp`.
- CONFIRMED: Grok Build Marketplace: "Browse official plugins in the Grok Build Marketplace for one-click installs from Customize", team marketplaces exist. Submission process: UNVERIFIED (not documented).
- CONFIRMED: Anthropic directory: two kinds (plugin bundle from a public GitHub repo, MCP connector by URL); portal `claude.ai/directory/manage`; automated validation and security scan per version; updates follow the tracked branch; listed plugins load in Claude Code as `orbweave@synced`; `claude plugin validate ./plugin --profile directory --strict` (needs Claude Code v2.1.305+). Addition: `claude-plugins-official` does not take submissions through the portal.
- CONFIRMED: Antigravity marketplaces `antigravity-plugins-official` (default for bare names) and `antigravity-plugins-partners`; `agy plugin validate` with `--strict` and `--json`; marketplace installs need an `agy` sign-in. Submission steps: UNVERIFIED (deferred to the "Build plugins" page).
- UNVERIFIED: Gemini gallery indexing via the `gemini-cli-extension` topic (geminicli.com does not say how listing works).
- CONFIRMED: Docker catalog docs still say PR to `docker/mcp-registry`, 24 h after approval, and `docker mcp catalog pull <oci-ref>` for custom catalogs.

### Section 4 (skills)

- CONFIRMED: the Vercel `skills` table lists about 49 agents in the shared `.agents/skills/` / `~/.agents/skills/` row (including Grok Build, Devin for Terminal, Junie, Kiro CLI, Windsurf, Zed, Warp), plus separate rows for Antigravity (`~/.gemini/config/skills/`), Claude Code and Continue. Kiro's default agent loads `.kiro/skills/` and `~/.kiro/skills/`; custom agents need `resources: ["skill://..."]`.
- CONFIRMED: claude.ai uploads, the Skills API and `package_skill.py` accept only `name`, `description`, `license`, `compatibility`, `metadata`, `allowed-tools` and fail hard on anything else. Precedence is enterprise > personal > project.
- CONFIRMED (resolves the open question in 11): Antigravity docs: the CLI reads `~/.gemini/config/skills/` (takes precedence over `~/.agents/skills/`), `~/.agents/skills/`, workspace `.agents/skills/`, plugin skills under `~/.gemini/config/plugins/<plugin>/skills/`, and also `~/.gemini/antigravity-cli/skills/` and `~/.gemini/skills/`. The Antigravity **IDE** lists only `~/.gemini/config/skills/` globally (legacy `~/.gemini/antigravity/skills/`), so the IDE does need the vendor-specific write; the CLI does not.
- CONFIRMED: Devin Desktop skills `.devin/skills/`, `~/.config/devin/skills/`, also `.agents/skills/`, `~/.agents/skills/` and legacy `.windsurf/skills/`. Since Devin reads `~/.agents/skills/`, `install-agent` does not need the Devin-specific write.
- CONFIRMED: Copilot CLI personal skills `~/.copilot/skills/<skill>/SKILL.md`.
- WRONG (partly): Amp's settings page lists `.agents/skills/`, `~/.config/agents/skills/`, `~/.agents/skills/`, `~/.config/amp/skills/`, `amp.skills.path` and Claude Code directories, but gives **no search order**; the order in the table is UNVERIFIED.
- UNVERIFIED: Junie skills path `~/.junie/skills/` and the import offer (not re-fetched).

### Section 5 (plugins)

- CONFIRMED: Claude Code manifest: only `name` required; reserved names are wider than stated: error for names starting `claude-`, `anthropic-`, `anthropics-`, `cc-plugin-`, for exactly `claude`, `anthropic`, `anthropics`, `claude-code`, `claude-mods`, and for `official` next to `claude`/`anthropic`; warning for `claude`/`anthropic` as a whole word elsewhere. `.mcp.json` loads first and manifest `mcpServers` merge after it; `mcpServers` accepts `.mcpb`/`.dxt` paths and https URLs; `${CLAUDE_PLUGIN_ROOT}`/`${CLAUDE_PLUGIN_DATA}` resolve in `command`, `args`, `env`; `skills` adds to the default scan; "Prefer `skills/` for new plugins"; claude.ai and Cowork refuse a plugin with a top-level `bin/`.
- CONFIRMED: install commands `claude plugin marketplace add owner/repo`, `claude plugin install orbweave@<marketplace>`, shell one-shot `--marketplace` (v2.1.292+), in-session `/plugin install ... --marketplace` (v2.1.275+); auto-update off by default for third-party marketplaces; omitting `version` uses the commit SHA.
- RISK (contradiction in 5.2): `--strict` "fails the run ... on warnings such as ... a missing `version`". The report suggests omitting `version` **and** running `claude plugin validate --strict` in CI. Pick one: either bump `version` every release (recommended, since the release job already opens a PR) or drop `--strict`.
- CONFIRMED: CLI hint `<claude-code-hint v="1" type="plugin" value="name@claude-plugins-official" />` on its own stderr line, gated on `CLAUDECODE` or `CLAUDE_CODE_CHILD_SESSION`; only for official marketplace names (`claude-community` is not one); interactive sessions only.
- CONFIRMED: Agent Plugins 1.1.0: root `plugin.json`, required `$schema` and `name`, closed schema (unknown top-level fields reported and ignored), vendor data under `extensions` with reverse-domain keys, root `mcp.json`, `command` bare or `./` with no placeholder expansion, `${PLUGIN_ROOT}`/`${PLUGIN_DATA}` in `args`, `env`, `cwd`, HTTPS required except loopback, `skills/`, `hooks.json` with the five events.
- RISK: OpenAI's own example root manifest declares the **1.0.0** schema URL. Confirm Codex and ChatGPT desktop accept `schemas/1.1.0/plugin.schema.json` before shipping, or use 1.0.0 (nothing we use needs 1.1).
- CONFIRMED (resolves open question): Codex marketplace entries need `policy.installation` (`AVAILABLE`, `INSTALLED_BY_DEFAULT`, `NOT_AVAILABLE`), `policy.authentication` (examples use `ON_INSTALL`) and `category` (examples use `"Productivity"`; full list UNVERIFIED). Sources may be `local` (path starting `./`), `url`, `git-subdir` or `npm`. `codex plugin marketplace add` accepts `owner/repo`, Git URLs or local paths; installing and testing happens in the ChatGPT desktop app. `.codex-plugin/plugin.json` is only a fallback when `extensions.com.openai` is absent.
- CONFIRMED: Copilot CLI: a root Agent Plugins manifest takes precedence over `.plugin/plugin.json` and `.claude-plugin/plugin.json`; marketplace lookup order is `marketplace.json`, `.plugin/marketplace.json`, `.github/plugin/marketplace.json`, `.claude-plugin/marketplace.json`; subdirectory install syntax `OWNER/REPO:PATH/TO/PLUGIN`. WRONG (overstated): the `${CLAUDE_PLUGIN_ROOT}`/`${COPILOT_PLUGIN_ROOT}` aliases are documented for a plugin-shipped agent's `mcp-servers` frontmatter, not as a general alias in `mcp.json`, and do not cover `${PLUGIN_DATA}` or env. Settings live in `~/.copilot/settings.json` (`config.json` user settings are ignored).
- RISK (manifest collision, not covered in 5.1): Antigravity reads `plugin.json` at the plugin root **or** `.antigravity-plugin/plugin.json`. The layout puts the Agent Plugins manifest at the root `plugin.json`, so Antigravity would read the closed-schema Agent Plugins file. Whether Antigravity accepts it is UNVERIFIED; put Antigravity's manifest in `.antigravity-plugin/plugin.json` and test which file wins. Also, Antigravity's workspace install dir is `.agents/plugins/`, the same directory that holds Codex's `.agents/plugins/marketplace.json`; opening the plugin repo itself as an Antigravity workspace may misread it (low impact, test once).
- CONFIRMED: Antigravity install from `https://github.com/<owner>/<repo>`, import from `~/.gemini/extensions/` or `~/.claude/plugins/` (`agy plugin import gemini|claude`), tools named `<plugin>_<server>`, global dir `~/.gemini/config/plugins/`. Subdirectory install: still UNVERIFIED.
- CONFIRMED: `gemini extensions install <github url>`; subdirectory install UNVERIFIED.

### Section 6 (per-client)

- CONFIRMED: Codex `~/.codex/config.toml`, project `.codex/config.toml` for trusted projects, shared by ChatGPT desktop, CLI and IDE extension; keys `command`, `args`, `env`, `startup_timeout_sec` (default 10), `tool_timeout_sec` (default 60), `enabled`; HTTP `url` + `bearer_token_env_var`; `codex mcp add orbweave --env K=V -- <cmd>`, `codex mcp list`. Remove command still UNVERIFIED. `CODEX_HOME` is not on that page (UNVERIFIED there, though long-standing).
- CONFIRMED: Grok Build desktop fields `type` (required, `"stdio"`), `command`, `args`, `env`, `envFile`; variables `${env:NAME}`, `${userHome}`, `${workspaceFolder}`, `${workspaceFolderBasename}`, `${pathSeparator}`; hosted Cloud Agents do not read `~/.cursor/mcp.json`; `vscode.cursor.mcp.registerServer()`. WRONG (minor): the docs mark `type` as required for stdio entries; write `"type": "stdio"`. UNVERIFIED: the `cursor.com/en/install-mcp` web wrapper (absent from the new install-links page).
- CONFIRMED: Grok Build TUI `~/.grok/config.toml`, project `.grok/config.toml` up to the git root, `[mcp_servers.orbweave]` with `command`, `args`, `env`, `url`, `headers`, `startup_timeout_sec`, `tool_timeout_sec`; `grok mcp add orbweave -- <cmd>`, `--scope project`, `grok mcp doctor [name] --json`; it loads `.cursor/mcp.json` below `config.toml` (`[compat.cursor] mcps = false` disables). `GROK_HOME` comes from add-mcp only. RISK: Grok docs say `~/.cursor/mcp.json` serves "the editor or the Grok Build TUI", so writing both files is redundant; writing only `~/.cursor/mcp.json` covers both surfaces, and writing both with the same key is harmless (config.toml wins).
- CONFIRMED: `code --add-mcp '{"name":...,"type":"stdio","command":...,"args":[...]}'`. RISK (design in 8.4): `code --add-mcp` writes the **editor format** to the VS Code profile, which is the deprecated Local harness. The strategy table should make `~/.copilot/mcp-config.json` the primary VS Code write (covers the Copilot harness and Copilot CLI) and treat `code --add-mcp` as legacy until Feb 2027. Also, `chat.mcp.discovery.enabled` has Copilot CLI discovery on by default for the Local harness, so writing both files may list the server twice there; `--status` should check.
- CONFIRMED: `chat.mcp.discovery.enabled` sources: Claude Desktop, Copilot CLI, Cursor global and workspace, Windsurf; only Copilot CLI is on by default; it does not affect Copilot harness sessions.
- CONFIRMED: Copilot CLI project MCP files `.mcp.json` or `.github/mcp.json` win over user definitions on name conflict. The "folder must be trusted" claim is UNVERIFIED on that page.
- CONFIRMED: Copilot cloud agent: Settings > Copilot > MCP servers, `mcpServers`, `type` one of `local`, `stdio`, `http`, `sse`, `command` and `args` required, `tools` required, secrets prefixed `COPILOT_MCP_`, `.github/workflows/copilot-setup-steps.yml` job `copilot-setup-steps`.
- CONFIRMED: Zed `context_servers` flat shape (`command`, `args`, `env`; remote `url`, `headers`). The settings file path is not stated on Zed's MCP page; add-mcp uses `~/Library/Application Support/Zed/settings.json` on macOS. Keep "detect both".
- CONFIRMED: Antigravity MCP file `~/.gemini/config/mcp_config.json`; marketplace plugins do not appear in it. The workspace `.agents/mcp_config.json` path remains UNVERIFIED.
- CONFIRMED: Goose `~/.config/goose/config.yaml` and YAML keys; deeplink `goose://extension?cmd=...&arg=...&id=...&name=...&description=...` with one `arg` per argument, all URL-encoded, and `timeout` listed as required; no persistent non-interactive add (`--with-extension` is per session). Windows path UNVERIFIED. Addition: add-mcp writes a project file `.goose/config.yaml`.
- CONFIRMED: Cline CLI `~/.cline/data/settings/cline_mcp_settings.json` with `CLINE_MCP_SETTINGS_PATH`. The VS Code globalStorage path is not on the page (UNVERIFIED there; it is the long-standing `saoudrizwan.claude-dev` path).
- CONFIRMED: Continue `.continue/mcpServers/` with `name`, `version`, `schema`; entry `type` is `sse`, `stdio` or `streamable-http`; Claude/Cursor JSON files can be dropped in; agent mode only. Global `~/.continue/mcpServers/` still UNVERIFIED.
- CONFIRMED: Junie `~/.junie/mcp/mcp.json` and `.junie/mcp/mcp.json`, key `mcpServers`. UNVERIFIED: `JUNIE_HOME`, "the IDE plugin always reads `~/.junie/mcp/mcp.json`", and the `^[a-zA-Z0-9_-]+$` name rule attributed to Junie in section 2 (not on the page). Addition: JetBrains Air uses `~/.jetbrains/mcp/mcp.json`.
- CONFIRMED: Kiro `~/.kiro/settings/mcp.json`, `.kiro/settings/mcp.json`, fields `command`, `args`, `env`, `disabled`, `autoApprove`, `disabledTools`, `requestTimeout`; only approved env vars expand. Addition: agent JSON `mcpServers` has the highest priority, then workspace, then user; `disabled: true` at a higher level wins.
- CONFIRMED: Amp `~/.config/amp/settings.json(c)`, Windows `%USERPROFILE%\.config\amp\settings.json`, workspace `.amp/settings.json(c)` searched upward to the repo root, key `amp.mcpServers`. WRONG/UNVERIFIED: "global servers need no approval, workspace servers do" is not what the settings page says; it says workspace settings ignore `amp.mcpPermissions`, and with no matching rule Amp allows the server.
- CONFIRMED: OpenCode `mcp.servers.orbweave`, `type: "local"`, `command` array, `environment`, `disabled` (not `enabled`), `cwd`, `timeout`; `opencode mcp add orbweave -- <cmd>` and `--global`. The V1 `mcp.orbweave` shape and the global path come from add-mcp (which also notes that adding to a mixed file writes V1).
- CONFIRMED: Warp `~/.warp/.mcp.json`, `.warp/.mcp.json`, reads `~/.claude.json`, `.mcp.json`, `~/.codex/config.toml`, `.codex/config.toml`, `~/.agents/.mcp.json`, `.agents/.mcp.json`; third-party global servers auto-spawn only with the setting on; project servers always need approval; `warp://settings/mcp`; `/agent-add-mcp` skill.
- CONFIRMED: LM Studio `lmstudio://add_mcp?name=...&config=<base64 JSON, percent-encoded>` (underscore). UNVERIFIED: the `https://lmstudio.ai/install-mcp` web wrapper and the `~/.lmstudio/mcp.json` path (neither is on the deeplink page).
- UNVERIFIED: the long-tail table (6.21) was not re-checked beyond confirming add-mcp's README is current.

### Section 7 (links)

- CONFIRMED: VS Code, Grok Build (base64 then URL-encode), Kiro (URL-encoded JSON), Goose (URL-encoded params, include `timeout`), LM Studio (base64), Claude Code, Codex, Copilot CLI, Gemini, Antigravity command forms. For Grok Build add `"type":"stdio"` to the encoded JSON.

### Section 8 (`install-agent` design)

- RISK: VS Code row of 8.4 should target `~/.copilot/mcp-config.json` first (see 6.6 note above).
- RISK: drop `roo` from the default client list (Roo Code shut down) and keep it behind `--client roo` at most.
- RISK: Devin and Antigravity CLI both read `~/.agents/skills/`, so the extra skill writes for them are unnecessary; Antigravity IDE (`~/.gemini/config/skills/`) still needs its own.
- No factual errors found in the file-edit rules, state file or uninstall design (they are design choices, not vendor facts). `jsonc-parser` (dprint) and `toml_edit` are real, maintained crates.

### Section 9 (frameworks)

- WRONG: LangChain Python. `MultiServerMCPClient` from `langchain-mcp-adapters` (archived) is replaced by `MCPAdapter` in `langchain.mcp` (`pip install "langchain[mcp]"`, `langchain>=1.4.0`, beta, raises `LangChainBetaWarning`). New snippet: `async with MCPAdapter({"mcpServers": {"orbweave": {"command": "orbweave", "args": ["mcp"]}}}) as adapter: tools = await adapter.list_tools()`. The JS package `@langchain/mcp-adapters` is separate (v2.0).
- CONFIRMED: OpenAI Agents SDK `MCPServerStdio(name=..., params={"command", "args"}, client_session_timeout_seconds=30)` (default 5); `MCPServerStreamableHttp(params={"url", "headers"})`; `HostedMCPTool` needs a `server_url` or connector and only works with hosted Responses API MCP.
- CONFIRMED with nuance: Vercel AI SDK `createMCPClient` from `@ai-sdk/mcp`; the docs' default stdio transport is `StdioClientTransport` from `@modelcontextprotocol/sdk/client/stdio.js`, with `StdioMCPTransport` from `@ai-sdk/mcp/mcp-stdio` as the alternative; HTTP `transport: { type: "http", url, headers }`; `await client.tools()`.
- UNVERIFIED: LlamaIndex snippet (not re-checked).

### Open questions in section 11, updated

- Codex `policy` values: answered above (partially: category list still open).
- Antigravity CLI skills directory: answered above (`~/.agents/skills/` is read by the CLI; IDE needs `~/.gemini/config/skills/`).
- Still open: subdirectory installs for `agy` and `gemini`; Docker catalog replacement; Grok Build marketplace submission and the `cursor.com/en/install-mcp` wrapper; `codex mcp remove`; Goose Windows path; Zed macOS path; whether Antigravity accepts an Agent Plugins root `plugin.json`; whether Codex accepts the 1.1.0 schema URL.

### Verification sources

- https://github.com/modelcontextprotocol/registry (docs/modelcontextprotocol-io/package-types.mdx, authentication.mdx, github-actions.mdx, quickstart.mdx; internal/validators)
- https://docs.grok.com/build/agents-window/mcp, https://docs.grok.com/build/agents-window/mcp/install-links, https://docs.grok.com/build/features/mcp-servers
- https://thenextweb.com/news/grok-build-cursor-rename-spacexsi-agents-window
- https://docs.devin.ai/desktop/cascade/mcp.md, https://docs.devin.ai/cli/reference/configuration/config-file
- https://geminicli.com/docs/extensions/, https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/
- https://www.antigravity.google/docs/cli/plugins, https://antigravity.google/docs/skills.md
- https://smithery.ai/future, https://www.pulsemcp.com/submit, https://mcp.so/submit
- https://claude.com/docs/directory/publish, https://code.claude.com/docs/en/plugins/publish, https://code.claude.com/docs/en/plugins-reference, https://code.claude.com/docs/en/plugins/cli-hints, https://code.claude.com/docs/en/skills
- https://developers.openai.com/apps-sdk/deploy/submission, https://developers.openai.com/plugins/build/plugins, https://learn.chatgpt.com/docs/extend/mcp?surface=cli
- https://agent-plugins.org/specification, https://developers.googleblog.com/agent-plugins-package-your-skills-tools-and-more/, https://github.blog/changelog/2026-08-12-agent-plugins-1-0-in-vs-code-copilot-cli-and-the-copilot-app
- https://code.visualstudio.com/docs/agents/reference/mcp-configuration, https://code.visualstudio.com/api/extension-guides/ai/mcp
- https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-plugin-reference, https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference, https://docs.github.com/en/copilot/how-tos/use-copilot-agents/coding-agent/extend-coding-agent-with-mcp
- https://zed.dev/docs/ai/mcp, https://zed.dev/docs/extensions/mcp-extensions
- https://goose-docs.ai/docs/getting-started/using-extensions
- https://kiro.dev/docs/mcp/share/, https://kiro.dev/docs/mcp/configuration/
- https://lmstudio.ai/docs/app/mcp/deeplink, https://opencode.ai/docs/mcp-servers/, https://docs.warp.dev/agent-platform/capabilities/mcp, https://ampcode.com/docs/cli/settings
- https://docs.continue.dev/customize/deep-dives/mcp, https://junie.jetbrains.com/docs/junie-cli-mcp-configuration.html, https://docs.cline.bot/mcp/mcp-marketplace, https://github.com/cline/mcp-marketplace
- https://glama.ai/blog/2025-07-08-what-is-glamajson, https://docs.docker.com/ai/mcp-catalog-and-toolkit/catalog/
- https://docs.langchain.com/oss/python/migrate/langchain-mcp-adapters, https://ai-sdk.dev/docs/ai-sdk-core/mcp-tools, https://openai.github.io/openai-agents-python/mcp/
- https://github.com/neon-solutions/add-mcp, https://github.com/vercel-labs/skills/blob/main/docs/agents.md
- https://www.morphllm.com/roo-code (Roo Code shutdown; corroborated by the archived `RooCodeInc/Roo-Code` repo)
- GitHub API (`archived`, `pushed_at`) for docker/mcp-registry, langchain-ai/langchain-mcp-adapters, RooCodeInc/Roo-Code, neondatabase/add-mcp, aaif-goose/goose, cline/mcp-marketplace
