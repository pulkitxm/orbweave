> Outcome: the chosen name is **orbweave**. This was the first naming pass; see `naming.md` for the final shortlist.

Naming results. Checks were run on 2026-12-24.

How I checked each name:
- **crates.io:** `cargo search`, then the exact-name API `https://crates.io/api/v1/crates/<name>` (404 means the name is free).
- **Homebrew:** `brew info --formula <name>` and `brew info --cask <name>`.
- **Distro packages:** Repology API `https://repology.org/api/v1/project/<name>`.
- **Domains:** `dig NS` on .com, .dev, .app and .sh.
- **Web:** searches for browsers, dev tools and trademarks with the same name.

## Candidates screened (26) and why most were dropped

Almost every plain English word in this space is already taken on crates.io.

| Name | Status | Main problem |
|---|---|---|
| flit | Out | Crate taken; Homebrew formula `flit` (Python packaging tool) |
| tern | Out | Crate taken; Homebrew formula `tern` |
| wisp | Out | Crate taken; `wisp-browser` crate (headless Servo browser), a direct overlap |
| skim | Out | Crate taken (the `sk` fuzzy finder) |
| skiff | Out | Crate taken; `skiff-cli` is an agent MCP CLI |
| kite, cairn, veer, vane, glint, loft, drift, glide, roam, tack, sprig, gyre, keel, rove, plume, fleet, spry, deft, eddy, tarn, rill | Out | Crate taken |
| glyde | Out | Crate is free, but Glide Browser (Firefox-based) exists and Glyde is an AI Chrome extension |
| alight | Out | Crate is free, but Alight Solutions and Alight Inc hold live ALIGHT marks for Class 9 software |
| volery | Out | Crate, brew and domains look free, but Schwarm Technologies filed a VOLERY mark for software and PaaS (serial 90865386); live status not confirmed |
| tabi | Out | Crate is free, but there are several Chrome and Firefox tab managers called Tabi, plus a BlackArch package `tabi` |
| hovr | Out | Crate is free, but several companies already use the name (HVR social browser, Hovr marketing tool, HOVR rideshare) |
| verve | Out | Crate is free, but the brand is crowded (adtech, coffee) and generic |
| brisa | Out | Crate is free, but Brisa is a known web framework (brisa-build, by Aral Roca) |
| jaunt | Out | Crate is free, but jaunt.com is an active app and the name carries Jaunt VR history |
| elan | Out | Homebrew cask `elan` and formula `elan-init` (Lean toolchain manager) |
| oar | Out | Debian packages `oar-*` (OAR batch scheduler) |
| tabi, swyft, veyo, aviar, sidle, hane | Weak | Free on crates.io but weak names, or already used by companies (Swyft, Veyo) |

## Ranked shortlist

**1. lope** (CLI: `lope`)
- **Free:** crates.io `lope` is free (404). There is no Homebrew formula or cask, Repology shows no distro package, and no browser is called Lope. I found no exact LOPE trademark in Class 9 (only similar marks: LOPEGO, LUPE, LOPTI).
- **Conflicts (minor):**
  - github.com/traylinx/lope: an AI-CLI sprint runner, 1 star, but it is in the agent-tooling space.
  - github.com/trstruth/lope: a terminal app, 1 star, last pushed 2025.
  - npm `lope` and `lope-cli` exist (old).
  - lope.com, .dev, .app and .sh are all registered.
- **Tagline:** "Browse at an easy lope: light, fast, built for agents."

**2. sprit** (CLI: `sprit`)
- **Free:** crates.io free, no Homebrew entry, no Repology entry, no software product or trademark found. sprit.sh returned no nameservers, so it may be available.
- **Conflicts:** npm and PyPI `sprit` are taken. It is easy to misread as "sprite" or "spirit". In German, "Sprit" is slang for fuel.
- **Meaning:** a sprit is the spar that spreads a sail, which evokes lightness and sailing.
- **Tagline:** "A small spar, a full sail: the agent-first browser."

**3. lanai** (CLI: `lanai`)
- **Free:** crates.io free, no Homebrew entry, no Repology entry, no software trademark found. lanai.sh returned no nameservers.
- **Conflicts:**
  - OpenJDK has a project called Lanai (the Metal rendering pipeline for Java2D). It is not a product or a command.
  - cisco-open/go-lanai is a small framework (7 stars).
  - Lanai is also a Hawaiian island.
- **Downsides:** the pronunciation (lah-NYE) is unclear to many people.
- **Fit:** a lanai is an open-air room, which matches "Spaces" well.
- **Tagline:** "Open-air spaces for humans and agents."

**4. rhumb** (CLI: `rhumb`)
- **Free:** crates.io free, no Homebrew entry, no Repology entry.
- **Conflicts:**
  - PyPI `rhumb` (satnam-sandhu/rhumb, 3 stars) is a frontend user-journey mapper.
  - "Rhumb: Sea Charts" is a mobile boating app.
  - GeographicLib ships a `RhumbSolve` tool.
  - All four domains are registered.
- **Downsides:** the silent b ("rum") is hard to spell and type.
- **Meaning:** a rhumb line is a constant-bearing navigation course.
- **Tagline:** "Hold a steady course across every tab."

**5. jibe** (CLI: `jibe`)
- **Free:** crates.io free, no Homebrew entry, no Repology entry, no browser or dev tool found.
- **Trademark risk is the highest of the five:**
  - JIBE serial 86843000 is registered for communications software. I believe it is the Jibe Mobile RCS platform that Google acquired, but I could not confirm the owner or its live status.
  - AP-JIBE is a live Class 9 mark.
  - Jibe is also the name of a recruiting-software company (acquired by iCIMS) and a maritime ERP vendor.
- **Meaning:** a jibe is a quick change of course when sailing; "jibes with" also means "fits".
- **Tagline:** "Change course instantly."

## Recommendation: lope

- It is the shortest name that passes every check: 4 letters, one syllable, impossible to mispronounce, and quick to type in agent commands (`lope open`, `lope tabs`, `lope mcp`).
- It is free on crates.io, Homebrew and distro repos, with no browser or trademark conflict found.
- The word means an easy, long-striding run: fast without strain, which fits "tiny and snappy".
- The only name clashes are two 1-star GitHub projects, and one of them is in agent tooling. That is low risk, but use a distinct skill or MCP server id such as `lope-browser` to avoid confusion.
- All the obvious domains are taken, so plan on something like `lope.so`, `getlope.app` or `lopebrowser.com`.
- **Fallback:** `sprit` if a clean domain matters more, or `lanai` if the Spaces metaphor matters most.

**Uncertainty:** these trademark checks used Justia and Markinton mirrors and web search, not a full USPTO, EUIPO or WIPO search. Run a USPTO Trademark Search and an EUIPO eSearch for the final name in Classes 9 and 42 before committing to it. A free crates.io name can also be claimed by someone else at any time, so reserve the crate early.

Sources:
- [traylinx/lope](https://github.com/traylinx/lope)
- [lope-cli on npm (socket.dev)](https://socket.dev/npm/package/lope-cli)
- [rhumb on PyPI](https://pypi.org/project/rhumb/)
- [Rhumb sea charts app](https://play.google.com/store/apps/details?id=com.rhumbapp)
- [JIBE trademark 86843000](https://trademarks.justia.com/868/43/jibe-86843000.html)
- [AP-JIBE trademark](https://trademarks.justia.com/902/87/ap-90287958.html)
- [Jibe recruiting acquisition by iCIMS](https://yespress.io/jibe-acquired-by-icims)
- [Schwarm Technologies (VOLERY mark)](https://trademarks.justia.com/owners/schwarm-technologies-inc-4914527)
- [ALIGHT trademark](https://trademark.justia.com/879/55/alight-87955539.html)
- [Alight Inc trademark portfolio](https://trademarkdir.com/owner/alight-inc)
- [Glide Browser](https://alternativeto.net/software/glide-browser/about)
- [Glyde](https://sourceforge.net/software/product/Glyde/)
- [Tabi tab manager (Firefox)](https://addons.mozilla.org/en-US/firefox/addon/tabi-tab-manager)
- [Brisa framework](https://dev.to/aralroca/introducing-brisa-full-stack-web-platform-framework-2lm1)
- [Hovr](https://slashdot.org/software/p/Hovr/)
- [Jaunt on WebCatalog](https://webcatalog.io/en/apps/jaunt-h)
- [LOPE-like marks (LOPEGO owner)](https://trademark.justia.com/owners/cinilope-llc-4567959)