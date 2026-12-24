# Naming research: agent-first webview browser

> Outcome: the chosen name is **orbweave**. This report is the research that led to it; the other candidates below were not picked.

Status: research, December 2026. Nothing here is legal advice. Trademark notes come from web searches and public aggregator records (Justia, fan wikis), not from a USPTO/EUIPO clearance search. Before launch, run a proper search on USPTO, EUIPO and WIPO Global Brand Database in classes 9 and 42.

## What the name has to carry

- A desktop browser on the system webview (wry: WKWebView, WebView2, WebKitGTK), tiny CPU and RAM footprint.
- Arc-like UI: Spaces as isolated data stores, sidebar, pinned and today tabs, folders, command bar.
- Agent-first: CLI, MCP server (stdio and streamable HTTP), skills, background tabs that reuse logged-in sessions, parallel tabs, keychain vault, demo recording.
- Shipped on every channel the owner already uses: `brew install pulkitxm/tap/<name>`, `curl -fsSL https://<name>.pulkit.page/install.sh | sh`, Ubuntu PPA, `snap install <name> --classic`, AUR `<name>-bin`, `winget install Pulkitxm.<Name>`, choco, scoop bucket, `npm i -g @pulkitxm/<name>`, `uvx <name>`, `cargo binstall <name>`, nix flake, `mise use github:pulkitxm/<name>`, `docker run pulkitxm/<name>`.
- Fits the family: edith, kimoyo, quinjet, bifrost, corvo.

npm and winget are namespaced to pulkitxm, so unscoped npm and the GitHub username are weak signals. The registries that actually block a release are crates.io, PyPI (for `uvx <name>`), snap, Homebrew, choco, AUR, Ubuntu/Debian archives, nixpkgs and scoop.

## Method

1. Started from the 107 candidates and the registry checker output (critical-registry score out of 10).
2. Dropped anything blocked on crates.io or PyPI (both are hard blockers for `cargo install <name>` and `uvx <name>`), anything taken in snap, AUR, choco or the Ubuntu/Debian archives, and generic words that will never rank in search.
3. Picked 12 for a deeper pass: web search for existing products and trademarks, GitHub API for the user/org name, `pulkitxm/<name>`, and colliding repos, and RDAP plus `dig` for `.com`, `.dev`, `.app`.
4. Ranked the survivors on: fit with the product story, fit with the owner's naming family, conflict risk, trademark risk, and how it feels to type a hundred times a day.

`nixpkgs: unknown` in the checker output means the checker was rate limited (403/429). None of the 12 is a known nixpkgs attribute; this should be confirmed with `nix search nixpkgs <name>` before launch, but it does not block anything because distribution is through the owner's own flake.

## The 12 shortlisted names

| # | Name | Score | Blocked on | GitHub user | .com | .dev | .app | Main conflict found |
|---|------|-------|-----------|-------------|------|------|------|---------------------|
| 1 | quadjet | 9 | nixpkgs (unknown) | free | taken (parked, GoDaddy) | free | free | none; two 0-star repos |
| 2 | slingring | 9 | nixpkgs (unknown) | free | taken | free | free | small repos: vlow/slingring (19 stars, dev containers, 2019), Blizaine/SlingRING (16 stars, AI tools gateway, 2023) |
| 3 | skeinjet | 10 | none | free | **free** | free | free | none at all; zero web or GitHub hits |
| 4 | benatar | 10 | none | taken (dormant, 0 repos) | taken (since 1996) | free | free | Pat Benatar, registered PAT BENATAR mark (entertainment) |
| 5 | orbweave | 10 | none | free | taken | free | free | near-collision: Orbweaver (R package, 21 stars; AI roleplay app, 7 stars) |
| 6 | eclector | 9 | nixpkgs (unknown) | taken (dormant, 0 repos) | taken | free | free | Eclector, a well-known Common Lisp reader library (132 stars, active) |
| 7 | kamartaj | 9 | nixpkgs (unknown) | taken (KamarTaj, dormant) | taken | free | free | none in software; high-profile Marvel location |
| 8 | sakaar | 9 | nixpkgs (unknown) | taken (dormant) | taken | taken | free | 97 GitHub repos use the name; also an Indian given name |
| 9 | riftly | 9 | nixpkgs (unknown) | taken (Riftly, dormant) | taken (for sale on BrandBucket) | likely free | taken | several small repos; generic "-ly" startup feel |
| 10 | vibrix | 10 | none | taken (dormant) | taken | taken | likely free | **VIBRIX TECHNOLOGIES** trademark application (May 2026) covering healthcare software |
| 11 | kestro | 9 | nixpkgs (unknown) | taken (org) | taken | taken | taken | sounds like Kestra (popular workflow orchestrator) and Kestral (YC AI app) |
| 12 | flynx | 10 | none | taken (52 repos) | taken | taken | taken | **Flynx is an existing Android browser** (bubble browser, covered by TNW, Product Hunt) |

Eliminated after the deeper pass:

- **flynx**: same product category. An Android browser called Flynx already exists and is still listed on AlternativeTo and Product Hunt. Every domain is taken and the GitHub user is active. Disqualified.
- **vibrix**: a VIBRIX TECHNOLOGIES trademark application filed in May 2026 covers healthcare software, which sits in the same classes a browser would file in. Disqualified.
- **kestro**: one letter from Kestra, a well-known automation tool that agents and developers already talk about. All three domains are taken. Too close.
- **riftly**: free on registries, but the `.com` is a premium listing and `.app` is taken. The "-ly" suffix reads as a generic SaaS name and does not fit the family.
- **sakaar**: 97 GitHub repos and `sakaar.dev` taken; search results will be crowded.
- **kamartaj**: clean on registries, but Kamar-Taj is a headline Marvel location used in film marketing and licensed merchandise, the spelling is ambiguous (kamartaj vs kamar-taj vs kamar taj), and it does not say "browser" or "agents". Honourable mention.

## Final top 6

### 1. quadjet

**Story.** The Quadjet is the four-engine prototype of the Quinjet, first seen in *Captain Marvel* (1995 setting) when Carol Danvers and Maria Rambeau fly it up to Mar-Vell's lab. It is the older, lesser-known sibling of the quinjet, so it slots straight into the owner's family next to `quinjet`. The product angle: a small, light craft that carries a crew (the user plus agents) and gets them anywhere quickly. Note: the candidate list says it is from *Agents of SHIELD*; that is not confirmed by any source found. It is a *Captain Marvel* film prop.

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR (`quadjet`, `-bin`, `-git`) | free |
| Ubuntu / Debian archives | free |
| nixpkgs | unknown (rate limited) |
| scoop main/extras | free |
| GitHub `pulkitxm/quadjet` | free |
| Docker Hub | free |
| GitHub user `quadjet` | free |
| Domains | `.com` taken (parked), `.dev` free, `.app` free |

**Conflicts found.** No product, browser or AI tool called Quadjet. Two empty GitHub repos (a DJI drone sandbox from 2023 and a 2015 stub). No trademark filings surfaced.

**Trademark risk.** Low to moderate. It is a Marvel film prop name, so Disney could object in theory, but it is a minor vehicle with no merchandise line found and no trademark filing surfaced. The owner already ships `quinjet`, which is the far more famous mark, so this adds little new exposure.

**CLI ergonomics.** 7 letters, two clean syllables, no awkward finger runs. `qj` is a natural short alias.

```
quadjet open https://github.com
quadjet tab new --space work --background
quadjet mcp
quadjet mcp --http :7777
quadjet agent run "file the expense report" --space work
quadjet space ls
quadjet vault add github.com
quadjet record --tab 3 demo.mp4
```

**Risk to watch.** Being one letter from `quinjet` could confuse people inside the owner's own ecosystem (`quinjet` vs `quadjet` in docs, tab completion, brew tap). If quinjet is already a browser-adjacent tool, that is a real cost. If it is unrelated, the pairing is a plus.

**Recommendation.** Top pick if the owner wants to keep the Marvel family. Every critical channel is free, `.dev` and `.app` are both free, and nothing else in software uses the name.

### 2. slingring

**Story.** Doctor Strange's sling ring opens a portal to anywhere you can picture. That is a browser: every tab is a portal onto a site, and Spaces are separate portals that never leak into each other. It is also the strongest metaphor for agents: an agent "slings" a background portal, does its errand, and closes it without disturbing your window.

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR | free |
| Ubuntu / Debian archives | free |
| nixpkgs | unknown (rate limited) |
| scoop main/extras | free |
| GitHub `pulkitxm/slingring` | free |
| Docker Hub | free |
| GitHub user `slingring` | free |
| Domains | `.com` taken, `.dev` free, `.app` free |

**Conflicts found.** No shipped product. Small GitHub projects: `vlow/slingring` (dev container manager, 19 stars, last push 2019), `Blizaine/SlingRING` (gateway to self-hosted AI tools through the browser, 16 stars, last push 2023), `hendychua/slingring` (feature branch manager, 6 stars, 2018). The Blizaine one is thematically close (AI plus browser) but inactive. Unrelated near-names: Slingr (low-code platform), Sling (scheduling app). "Ring sling" is a common baby-carrier term, which will pollute some searches.

**Trademark risk.** Moderate. The Sling Ring is sold as an officially licensed Marvel prop replica (Hot Topic, BoxLunch, Entertainment Earth) and appears as a Hasbro accessory, so Disney actively commercialises the term in merchandise. No standalone "SLING RING" software mark was found, but it is more recognisably Marvel IP than Quadjet.

**CLI ergonomics.** 9 letters, but the run `s-l-i-n-g-r-i-n-g` is easy on the home row and reads as two real words. `sr` or `sling` as aliases.

```
slingring open https://linear.app
slingring tab new --space personal --background
slingring mcp
slingring agent run "check my PR reviews" --tabs 4
slingring space new client-acme
slingring vault login github.com
```

**Recommendation.** Best story-to-product fit of the whole list. Pick it if the metaphor matters more than shortness and the owner is comfortable with slightly higher Marvel exposure.

### 3. skeinjet

**Story.** A skein is a flock of geese flying in formation, each bird taking a turn at the front so the whole group goes further. Add "jet" as a nod to quinjet. It is a swarm of agents flying together at speed, with a light, efficient body. The word "skein" also means a coil of thread, which ties back to "the web".

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR | free |
| Ubuntu / Debian archives | free |
| nixpkgs | free |
| scoop main/extras | free |
| GitHub `pulkitxm/skeinjet` | free |
| Docker Hub | free |
| GitHub user `skeinjet` | free |
| Domains | **`.com` free**, `.dev` free, `.app` free |

**Conflicts found.** None. Zero GitHub repositories with the name, no products, no web pages beyond textile-dyeing patents that use "skein" and "jet" separately. It is the only name on the list with the `.com` unregistered.

**Trademark risk.** Very low. It is a coined compound with no Marvel or third-party ownership.

**CLI ergonomics.** 8 letters. "Skein" is pronounced "skayn", which some people will not know, and the `-einj-` cluster is slightly awkward to type. `sj` as an alias.

```
skeinjet open https://mail.google.com
skeinjet mcp
skeinjet agent run "triage inbox" --tabs 6 --background
skeinjet space ls
```

**Recommendation.** The safest name on the list, and the only one where the owner can own `.com`, `.dev` and `.app` together. Choose it if trademark safety and a clean search footprint matter more than an instantly recognisable Marvel reference.

### 4. benatar

**Story.** The Benatar is the Guardians of the Galaxy's ship in *Infinity War* and *Endgame* (after the Milano was wrecked). It carried the whole crew, each doing their own job. The product reading: one small ship holding the user and a crew of agents.

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR | free |
| Ubuntu / Debian archives | free |
| nixpkgs | free |
| scoop main/extras | free |
| GitHub `pulkitxm/benatar` | free |
| Docker Hub | free |
| GitHub user `benatar` | taken (dormant, 0 public repos) |
| Domains | `.com` taken (registered 1996), `.dev` free, `.app` free |

**Conflicts found.** No software product. About 19 small GitHub repos use the word, all personal or company websites. The dominant meaning on the web is the singer Pat Benatar; search results for "benatar" will be hers for years.

**Trademark risk.** Moderate, for an unusual reason. Marvel named the ship after Pat Benatar, and "PAT BENATAR" is a registered and renewed US mark (entertainment services). A browser is a different class, so direct infringement is unlikely, but it is a living person's surname and an established brand, which raises right-of-publicity and confusion concerns. Benatar is also a real family name.

**CLI ergonomics.** 7 letters, three soft syllables, very easy to type. `bn` alias.

```
benatar open https://notion.so
benatar mcp
benatar agent run "book the flight" --space travel
benatar space new side-project
```

**Recommendation.** Perfect on registries and nice to type, but the name belongs to Pat Benatar in most people's heads and in search engines. Keep it as a backup, not the lead.

### 5. orbweave

**Story.** Orb-weaver spiders build the classic wheel-shaped web: precise, light, and strong. The browser builds a precise web of Spaces and tabs and lets many threads (agents) work across it. It says "web" without saying "web".

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR | free |
| Ubuntu / Debian archives | free |
| nixpkgs | free |
| scoop main/extras | free |
| GitHub `pulkitxm/orbweave` | free |
| Docker Hub | free |
| GitHub user `orbweave` | free |
| Domains | `.com` taken, `.dev` free, `.app` free |

**Conflicts found.** Nothing named exactly "orbweave". Close: "Orbweaver", an R package for graph data (21 stars), and "OrbWeaver", a self-hosted AI roleplay app (7 stars, alpha, active December 2026). Also "Orbit Weave", an itch.io game. These are small, but the AI roleplay one is in the AI space and could grow.

**Trademark risk.** Low. Descriptive-ish English compound, no Marvel tie. Not part of the owner's Marvel family.

**CLI ergonomics.** 8 letters, two clear syllables, everyone can spell it on first hearing. `ow` alias.

```
orbweave open https://github.com
orbweave mcp --http :7777
orbweave agent run "collect pricing pages" --tabs 8
orbweave space ls
```

**Recommendation.** Strong non-Marvel option with a clear "web" story and a free GitHub user. Slight risk from the "Orbweaver" projects. Good pick if the owner wants the browser to stand apart from the Marvel family.

### 6. eclector

**Story.** The Eclector is Yondu's Ravager mothership in *Guardians of the Galaxy*. It launches many small crews on their own missions and pulls them back in. That is exactly how background agent tabs work: one mothership, many parallel errands.

**Registry availability**

| Registry | Status |
|---|---|
| crates.io | free |
| PyPI | free |
| npm (unscoped) | free |
| snap | free |
| Homebrew formula/cask | free |
| Chocolatey | free |
| AUR | free |
| Ubuntu / Debian archives | free |
| nixpkgs | unknown (rate limited) |
| scoop main/extras | free |
| GitHub `pulkitxm/eclector` | free |
| Docker Hub | free |
| GitHub user `eclector` | taken (dormant, 0 public repos) |
| Domains | `.com` taken, `.dev` free, `.app` free |

**Conflicts found.** Eclector is a well-known portable Common Lisp reader (`s-expressionists/Eclector`, 132 stars, active in 2026, shipped through Quicklisp and ocicl). Different ecosystem and audience, but it is a real, maintained software project with the exact name, and it owns the top search results among developers.

**Trademark risk.** Low to moderate. A minor Marvel ship name with no merchandise or filings found. The Lisp library is open source and unlikely to have a registered mark, but it has prior use in software.

**CLI ergonomics.** 8 letters, a little harder to spell from hearing (ec-lector vs eclecter vs eklector). `ec` alias.

```
eclector open https://calendar.google.com
eclector mcp
eclector agent run "rsvp to invites" --tabs 3 --background
```

**Recommendation.** Great story for parallel agents, all registries free, but the Lisp reader collision and the spelling make it a sixth choice.

## Side-by-side

| Rank | Name | Registries | .com / .dev / .app | Software conflicts | Trademark risk | Family fit | Story fit | Typing |
|---|---|---|---|---|---|---|---|---|
| 1 | quadjet | all free | taken / free / free | none | low to moderate (minor Marvel prop) | excellent (quinjet sibling) | good | easy, 7 |
| 2 | slingring | all free | taken / free / free | small, inactive repos | moderate (licensed Marvel prop) | very good | excellent | easy, 9 |
| 3 | skeinjet | all free | **free / free / free** | none | very low | good (jet) | good | slightly awkward, 8 |
| 4 | benatar | all free | taken / free / free | none in software | moderate (Pat Benatar) | very good | good | easiest, 7 |
| 5 | orbweave | all free | taken / free / free | Orbweaver projects | low | weak (not Marvel) | very good | easy, 8 |
| 6 | eclector | all free | taken / free / free | Eclector Lisp library | low to moderate | very good | excellent | spelling risk, 8 |

## Recommendation

Go with **quadjet** if the owner wants to stay in the Marvel family: it is free on every critical registry, the GitHub user and `pulkitxm/quadjet` are free, `quadjet.dev` and `quadjet.app` are free, nothing else in software uses the name, and it is a natural sibling of `quinjet`. The one thing to decide first is whether being one letter from quinjet will confuse the owner's own users.

If that confusion is a problem, or if the owner wants the name that explains the product best, pick **slingring**: a tab is a portal, and the sling ring is the thing that opens portals.

If the browser becomes a serious public product and trademark safety starts to matter more than the Marvel joke, pick **skeinjet**. It is the only candidate with no conflicts anywhere and with `.com`, `.dev` and `.app` all unregistered.

Before committing, whichever name wins:

1. Register `<name>.dev` and `<name>.app` (and `skeinjet.com` if it wins), and set up `<name>.pulkit.page`.
2. Reserve the packages on day one, even as placeholders: crates.io, PyPI, `@pulkitxm/<name>` on npm, snap, the AUR `-bin` entry, Docker Hub `pulkitxm/<name>`, and the winget `Pulkitxm.<Name>` id.
3. Confirm nixpkgs with `nix search nixpkgs <name>`; the checker could not reach it.
4. Run a proper trademark search in classes 9 and 42 (USPTO TESS/TSDR, EUIPO, WIPO). For the Marvel names, check Marvel Characters, Inc. filings specifically.

## Sources

- Quadjet in *Captain Marvel*: [MCU Wiki, Quinjet](https://marvelcinematicuniverse.fandom.com/wiki/Quinjet), [Inside the Magic, What is a Quinjet](https://insidethemagic.net/2021/05/what-is-a-quinjet-marvel-ne1mmb/)
- Sling Ring merchandise: [Entertainment Earth replica](https://www.entertainmentearth.com/product/doctor-strange-sling-ring-prop-replica/cg84339), [Hot Topic replica](https://www.hottopic.com/product/marvel-doctor-strange-sling-ring-replica/32988574.html), [Hasbro Pulse, Defender Strange](https://eu.hasbropulse.com/collections/all/products/marvel-legends-series-defender-strange)
- Marvel trademark portfolio: [Justia, Marvel Characters, Inc.](https://trademark.justia.com/owners/marvel-characters-inc-2453901/page31), [Marvel Phase 4 to 6 filings](https://www.expertclick.com/NewsRelease/Marvel-Files-34-New-Trademark-Applications-for-Its-Phase-4-5-and-6-Slate-of-Movies,2023273757.aspx)
- Pat Benatar mark: [Justia, PAT BENATAR](https://trademarks.justia.com/756/10/pat-75610421.html), [Wikipedia, Pat Benatar](https://www.Wikipedia.com/wiki/Pat_Benatar)
- Flynx Android browser: [The Next Web](https://thenextweb.com/news/flynx-android-browser-app-works-in-the-background-to-line-up-your-links), [AlternativeTo](https://alternativeto.net/software/flynx/about/), [Product Hunt](https://www.producthunt.com/posts/flynx)
- Vibrix filings: [Justia, VIBRIX TECHNOLOGIES](https://trademarks.justia.com/998/00/vibrix-99800409.html), [Justia, VIBRIX SUPPLEMENTS](https://trademarks.justia.com/998/00/vibrix-99800415.html)
- Kestra and Kestral: [G2, Kestra](https://ai.g2.com/marketplace/tools/kestra), [YC, Kestral](https://www.ycombinator.com/companies/kestral)
- OrbWeaver AI app: [GitHub wiki mirror](https://github-wiki-see.page/m/Inktomi93/OrbWeaver/wiki)
- GitHub checks: GitHub REST API (`users/<name>`, `repos/pulkitxm/<name>`, repository search), run December 2026.
- Domain checks: Verisign RDAP for `.com`, Google Registry RDAP for `.dev` and `.app`, plus `dig NS/A`, run December 2026. "Likely free" means RDAP was rate limited and `dig` showed no nameservers.
