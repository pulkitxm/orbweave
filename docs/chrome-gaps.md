# Chrome feature gap list

This list compares orbweave with the features people use in Chrome. Every gap is either planned or explicitly out of scope, so nothing is missing by accident. Statuses hold for macOS, Windows and Linux; a note says where one of them differs.

| Status | Meaning |
|---|---|
| Built | Works today, with the registry command or setting named |
| Partial | Some of it works; the note says what is left |
| Engine | The OS web engine provides it and orbweave does not turn it off; "unverified" means no orbweave test covers it yet |
| Planned | Not built yet, and will be |
| Out of scope | Will not be built; the note says why and what covers the need instead |

## Tabs and windows

| Chrome feature | Status | orbweave |
|---|---|---|
| Tabs, pin, duplicate, move, mute | Built | `tab.pin`, `tab.duplicate`, `tab.move`, `mute` |
| Reopen closed tab | Built | `tab.reopen`, `archive.search`, `archive.restore` |
| Tab groups | Built | Sidebar folders (`folder.*`) and task groups (`group.*`) |
| Tab search | Built | Command bar (`palette.open`), `tab.find` |
| Memory Saver | Built | `tab.sleep`, `tabs.sleep.others`, `tab.keep.awake`, `tabs.sleep_after_minutes` |
| Split view | Built | `split.*`, up to four panes |
| New window, full screen | Built | `window.new`, `window.fullscreen`, plus `window.quick` and `peek` |
| Incognito window | Built | Ephemeral Spaces (Cmd+Shift+N, `space.create` with `ephemeral`): a website data store kept only in memory, never saved, and left out of history and backups |
| Profiles | Built | Spaces, each with its own website data store (`space.*`) |
| Session restore | Built | `general.restore_session`, `tabs.lazy_restore` |
| Right-click menu | Built | Drawn by orbweave from registry commands; `general.system_context_menu` brings back the system menu |
| Themes | Built | Light and dark, Space colors and accents (`space.set`) |
| Home page | Built | `orbweave://start`: search, favorites, unread reading list and recently closed tabs of the Space; `general.new_tab_url` replaces it |

## Bookmarks, history and downloads

| Chrome feature | Status | orbweave |
|---|---|---|
| Bookmarks | Built | Favorites row, pinned tabs and folders (`favorite.*`, `folder.*`) |
| Bookmarks bar | Out of scope | The sidebar replaces it |
| Reading list | Built | Per Space, in the Library (`reading.*`), Cmd+Shift+D or the right-click menu |
| History, search, clear | Built | `history.search`, `history.show`, `history.clear`, `privacy.record_history` |
| Downloads list, open, reveal, retry | Built | `downloads.show`, `download.open`, `download.reveal`, `download.retry`. On Windows, programs and scripts are never opened |
| Download location | Built | `general.downloads_dir`. `general.ask_where_to_save` asks where to save each file with the system save dialog |
| Import from other browsers | Built | Bookmarks and Arc Spaces (`import.*`), passwords from a CSV file (`vault.import`) |

## Pages

| Chrome feature | Status | orbweave |
|---|---|---|
| Find in page | Built | `find.in.page`, `find.next`, `find.previous` |
| Zoom, remembered per site | Built | `zoom.in`, `zoom.out`, `zoom.reset` |
| Print, save page, view source | Built | `tab.print`, `tab.save`, `tab.view.source`. The print dialog is on macOS, Linux and Windows |
| Copy link, copy as Markdown | Built | `tab.copy.url`, `tab.copy.markdown` |
| PDF viewer | Engine | WebKit shows PDFs in the tab. Agents read the text of a PDF file with `file_read` on every system |
| Picture in picture | Engine | The controls of the page or the engine, on macOS and Windows. WebKitGTK has none |
| Spell check | Built | `general.spell_check`, on by default. Linux uses the dictionary of your locale and is tested; macOS uses the system spell checker. WebView2 has no switch for it, so on Windows a script turns it off per field from the next page load |
| Translate | Built on macOS | `tab.translate`, Cmd+Opt+L or the right-click menu: the text of the page, translated on this computer by the system. Windows and Linux have no system translator to use |
| Reader mode | Built | `tab.reader`, Cmd+Opt+R or the right-click menu: the article alone in a clean column |
| Extensions | Out of scope | OS engines cannot run Chrome extensions. Boosts (`boost.*`) cover per-site CSS and JavaScript, Shields cover blockers, and agents cover automation |

## Search and the address bar

| Chrome feature | Status | orbweave |
|---|---|---|
| Omnibox search and suggestions | Built | Command bar with engine suggestions (`engine.*`, `suggest_url`) |
| Site search keywords | Built | `engine.add`, `engine.set` |
| Keyboard shortcuts | Built | Every binding can be changed (`shortcuts.*`), which Chrome does not offer |

## Privacy and security

| Chrome feature | Status | orbweave |
|---|---|---|
| Clear browsing data | Built | `data.clear.show` opens the dialog. `data.clear`, `site.data.clear`, `privacy.clear_history_on_exit`. WebKitGTK cannot limit cookies to a time span. WebKit dates a site's storage by its main database file and misses what an open site just wrote, so storage is not limited on macOS and Linux. Site permissions carry no time anywhere. In all these cases the dialog says before that older ones go too. WebView2 cannot list every site, so on Windows a site known only by its local storage is not listed, and clearing one site's cache empties the whole Space's HTTP cache |
| Site settings and permissions | Built | Allow, Allow every time or Block, kept per origin and Space. `permission.respond`, `site.permissions`, `site.permissions.list`, `site.permissions.set`, `site.permissions.reset`. WebKitGTK does not say which frame asks, so on Linux a page that holds a frame of another site which may use the permission asks each time |
| HTTPS upgrades | Built | `privacy.https_upgrade`. macOS upgrades the sites WebKit knows. Linux and Windows try https first and fall back to http |
| Ad and tracker blocking | Built | Shields with EasyList and EasyPrivacy, per-site control (`shields.*`), which Chrome does not offer. Nearly every EasyList and EasyPrivacy rule is applied, including scripted selectors; `cargo run -p orbweave-core --example filters -- <list.txt>` prints what is applied, approximated and dropped. There is no count of blocked requests per tab, and orbweave does not estimate it. WKWebView has no public API for what a content rule list blocked. WebKitGTK reports it only as a console message to a web process extension: the message comes twice for one image, script or preload that the page parser saw early, also comes for connection hints and pop-ups, and never comes in private tabs. On Windows orbweave matches the rules itself, and cross-site frames keep their placeholders |
| Link tracking removal, Global Privacy Control, fingerprinting protection | Built | `privacy.clean_links`, `privacy.global_privacy_control`, `privacy.fingerprint_protection`. On Linux and Windows requests also carry the `Sec-GPC` header. Canvas, WebGL and audio readings carry noise that differs per site and per Space, and on Linux the core count is reported as 2, 4 or 8. Fonts, screen size and time zone are not hidden. On Windows, link cleaning covers opened addresses and clicked links, not redirects or addresses set by a page's script |
| Bounce tracking | Built | Part of `privacy.clean_links`: an address of a known tracking redirector that carries its destination opens the destination directly. A short in-house list, http and https destinations only, with the same Windows limits as link cleaning. On Linux a site that was only passed through by a redirect also loses its cookies, storage and cache after about an hour, unless the person has visited it. This part follows `privacy.block_third_party_cookies` |
| Cookie notice blocking | Built | `privacy.block_cookie_notices`, off by default: the EasyList Cookie List through the same code as the other lists |
| WebRTC address protection | Built, partly | `privacy.webrtc`: relayed connections only, by a page script on macOS and Windows that a page can undo, plus a start-up option on Windows. WebKitGTK pages have no WebRTC |
| Autoplay | Built | `privacy.autoplay`: `allow`, `block_audible` or `block`. Per site through Shields on Linux only |
| Forget a site when closed | Built | `shields.forget`, `privacy.forget_on_close`: cookies and storage go when the site's last tab in a Space closes |
| Referrer trimming | Built | `privacy.trim_referrer`: other sites see only the origin, even when a page asks for more. |
| Third-party cookie blocking | Built | WebKit Intelligent Tracking Prevention. `privacy.block_third_party_cookies` switches it on Linux, where it also refuses service workers and shared workers in frames of other sites, and embedded addresses of other sites that carry a user name. `docs/privacy.md` lists what each way of tracking achieves. `privacy.separate_caches`, Linux only and off by default, keeps answers of other sites out of the shared cache. On macOS it is always on: WebKit has no public switch, so the setting has no effect there and `shields.status` reports `fixed_on`. On Windows it uses the cookie controls of the WebView2 debugging protocol. The tracking prevention of WebView2 is off: orbweave has its own lists, and WebView2 delayed some starts by 5 seconds to load its own |
| Safe Browsing warnings | Built | `privacy.safe_browsing`. macOS uses WebKit fraudulent website warnings (engine, unverified). On Linux and Windows orbweave checks page addresses locally against the URLhaus malware list and a phishing list, and shows its own warning, which only a person can pass. SmartScreen stays off on Windows: it would send the addresses you open to Microsoft |
| Password manager | Built | Passwords live in the OS keychain; save offers, filling on sign-in forms, a Passwords section in settings, CSV import and export (`vault.*`) |
| Passkeys | Partial | `passkey.agent` for agents; signing in to sites with passkeys needs Apple's browser passkey entitlement, which is planned |
| Address and card autofill | Built | Fill profiles and saved cards are offered on address and payment forms; card numbers live in the OS keychain, and an Addresses and cards section in settings manages both (`profile.*`, `card.*`). Payment fields inside frames from another site are not filled |

## Sync and accounts

| Chrome feature | Status | orbweave |
|---|---|---|
| Google account sync | Out of scope | No account system. Encrypted backups of settings and sessions go to iCloud, cloud drives and GitHub (`backup.*`); machines that use the same destination share settings and Space layout through it (`backup.sync_settings`, `backup.sync`) |
| Send tab to your devices | Out of scope | No account system to route it |
| Cast | Out of scope | Not available to OS engines |
| Built-in AI assistant, Lens, Live Caption | Out of scope | Agents connect through the CLI, MCP and skills instead |

## Developers and maintenance

| Chrome feature | Status | orbweave |
|---|---|---|
| DevTools | Built | The engine's Web Inspector (`devtools.open`, `devtools.console`). On Linux and Windows the console command opens the inspector without switching to its Console tab |
| Task manager | Built | `orbweave://tasks` (`tasks.show`): every open tab with its Space, state, Sleep and Close. Memory and CPU come from each page's process on macOS, Windows and Linux |
| Accessibility checks | Built | `a11y.audit` |
| Automatic updates | Built | `update.*`, signed packages from the update service |
