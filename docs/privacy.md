# What a site can learn, measured

The Linux column is measured with default settings by `crates/orbweave/tests/e2e_tracking.rs`: local https sites with different names try to recognise one person. Run it with `cargo test -p orbweave --test e2e_tracking -- --nocapture` to print every verdict.

The macOS and Windows columns come from the code and from what their engines are known to do. They were not measured for this table. "Not checked" means that nobody has looked.

- **Blocked**: the tracker learns nothing.
- **Reduced**: it learns less, or something that differs per site.
- **Open**: it works for the tracker.

## Recognising a person on another site

| Way | Linux | macOS | Windows |
|---|---|---|---|
| Third-party cookies | Blocked | Blocked, always on in WebKit | Blocked through the cookie controls of the debugging protocol |
| localStorage, sessionStorage, IndexedDB, Cache Storage in a frame | Blocked | Blocked by WebKit | Blocked by WebView2 |
| Storage access without a click | Blocked | Blocked | Blocked |
| HTTP cache and ETag | **Open**. Blocked with `privacy.separate_caches` | Blocked, WebKit keeps a cache per site | Blocked, WebView2 keeps a cache per site |
| HTTP cache through a site's own service worker | **Open**, also with `privacy.separate_caches` | Blocked | Blocked |
| Service workers and shared workers in a frame | Blocked, they are refused | Allowed, WebKit keeps them apart per site | Allowed, WebView2 keeps them apart per site |
| HSTS (a forced https address as a mark) | Blocked, embedded requests do not see it | Not checked | Not checked |
| HTTP sign-in planted by an address such as `https://name@tracker.example` | Blocked | Not checked | Not checked |
| `window.name` | Blocked | Blocked | **Open** between sites in one tab |
| Pop-ups and new tabs that carry a name, an opener or storage | Blocked, every pop-up is a new tab of its own | Blocked the same way | Not checked |
| Site icons | **Open** within a Space: the server sees whether an icon was asked for again. No cookie, referrer or ETag is sent. Blocked between Spaces | Expected to be the same | Expected to be the same |
| Redirect through a tracker | **Open** for up to an hour, then the tracker's data is cleared unless the person visited it | Left to WebKit | **Open**, apart from known redirectors |
| Link decoration, known names such as `fbclid` | Blocked | Blocked | Blocked for clicks and opened addresses, **open** when a script opens the link |
| Link decoration, a name only the tracker knows | **Open** | **Open** | **Open** |
| Referrer | Reduced to the site | Reduced to the site | Reduced to the site |
| Link pings (`<a ping>`) | Blocked | **Open**, WebKit has no public switch | Turned off by an engine option, not checked |
| Beacons and requests that outlive a page | Reduced: no cookie, and only the site as referrer | Not checked | Not checked |
| Disguised subdomain trackers (CNAME) | Reduced: the cookie stays on that one site. Only the filter lists know such names, orbweave does not look at DNS | The same | The same |

## Recognising a machine

| Way | Linux | macOS | Windows |
|---|---|---|---|
| Canvas, WebGL and audio readings | Reduced, different per site, Space and launch | Reduced | Reduced |
| Graphics card name | Blocked | Blocked | **Open** |
| Processor cores | Reduced to 2, 4 or 8 | Reduced | Reduced |
| Clock steps | Reduced to 1 ms | Reduced | **Open** |
| WebRTC addresses | Blocked, there is no WebRTC | **Open** unless `privacy.webrtc` is `proxied_only`, which a page can undo | The same, plus an engine option |
| Battery, network, memory, USB, Bluetooth | Blocked, the interfaces do not exist | Some exist | Some exist |
| Cameras and microphones before a permission | Blocked | Blocked | Blocked |
| Installed fonts | **Open** | Not checked | Not checked |
| Screen size and time zone | **Open** | **Open** | **Open** |
| IP address | **Open**, only a VPN or proxy hides it | **Open** | **Open** |

## What the engines do not allow

- WebKitGTK shares one HTTP cache between all sites of a Space and has no switch to divide it. `privacy.separate_caches` keeps files of other sites out of it instead, so they are downloaded each time. That is why it is off by default. It does not cover requests of service workers.
- WebKitGTK can switch cookies of other sites off for a Space, not for one site.
- WKWebView has no public switch for tracking prevention, link pings or the cache.
- WebKitGTK counts every script that orbweave or an agent runs in a page as a click of the person. On Linux a page can take that for a real click, for example to start sound. On macOS orbweave runs its own scripts without that, and only an agent's actions and scripts count as a click.
- WebView2 lets a page read the graphics card and an exact clock. orbweave does not cover these with a script.
- No engine lets orbweave look up where a subdomain points before a request.
- A pop-up opens as a tab without an opener. It cannot recognise the person, but a sign-in that reports back through `window.opener` does not finish. A sign-in by redirect or in a frame does.

## Switching protection off for one site

`orbweave shields site example.com --state down`, or the shield in the address pill, turns these off on that site: filter lists, changed canvas, WebGL and audio readings, link cleaning, on Linux the refusal of workers in frames and autoplay limits, and on macOS and Windows the WebRTC script. Cookies of other sites, the trimmed referrer, refused sign-ins in addresses, link pings and the privacy signal stay as they are everywhere.

Tests keep a sign-in frame, a sign-in by redirect, a payment through a bank and back, a video, a map and a canvas game working with everything on.

## Filter lists

Measured on 26 December 2026 with the lists of that day.

| List | Rules | Exact | Approximate | Dropped |
|---|---|---|---|---|
| EasyList | 85,705 | 85,684 | 9 | 12 |
| EasyPrivacy | 57,237 | 57,191 | 30 | 16 |
| EasyList Cookie List | 25,493 | 25,490 | 0 | 3 |

The 31 dropped rules: 11 use a scriptlet orbweave does not have, 6 set style properties, 3 add styles that load something, 2 are for plug-ins, 2 have a selector the engine does not know, 2 name a site the engine cannot name, 2 have an address outside ASCII, and one each excepts a single replacement, names request methods or rewrites a page. The approximate ones get a neutral file or a block instead of their own replacement. `cargo run -p orbweave-core --example filters -- <list.txt>` prints this for any list, and `--windows` prints it for Windows.

- **Updates.** orbweave looks when it starts and every hour, and downloads a list that is older than 24 hours. An unchanged list costs one short answer (ETag). A failed download, a list over 16 MB, an answer without rules, or a web page in place of a list keeps the old list. `shields status` shows the error.
- **Reading.** A release build converts EasyList in 0.29 s, EasyPrivacy in 0.21 s and the cookie list in 0.05 s, away from the main thread.
- **Each page on Linux.** A local page with 400 elements and 60 scripts of another site loads in 52 ms with both lists and in 21 ms without, the middle of 25 loads. The page's process takes 173 MB instead of 165 MB. `real_lists_cost_each_page_little` in `e2e_shields.rs` measures it.
- **Windows** matches in orbweave itself: both lists take 8.4 MB, and one request takes 0.09 ms in a debug build.

## What orbweave itself connects to

A new profile was started on Linux and left alone, with every connection sent through a recording proxy and every network call of all its processes traced.

In 65 minutes it made five connections: two to `easylist.to` and two to `malware-filter.gitlab.io` within the first three seconds, and one to `orbweave.pulkit.page` after two minutes. The rest of the hour was silent. The trace shows no connection around the proxy and no name lookup, only one more to an address of the computer itself, when the browser was closed.

`a_fresh_start_asks_only_for_its_lists` keeps the start this way.

| Host | When | Why | How to stop it |
|---|---|---|---|
| `easylist.to` | First start, then once a day | EasyList and EasyPrivacy | `privacy.block_trackers` |
| `secure.fanboy.co.nz` | Once a day, only with `privacy.block_cookie_notices` | EasyList Cookie List | Off by default |
| `malware-filter.gitlab.io` | First start, then about twice a day | Lists of dangerous sites, checked on the computer | `privacy.safe_browsing` |
| `orbweave.pulkit.page` | One to two minutes after the start, then about every five hours | Asks for a new version | `orbweave update settings set --no-automatic` |

List requests carry `orbweave/` and its version as the user agent, no cookie and no identifier. Site icons are loaded from the sites you open. Search suggestions are off until you give an engine a suggestion address. Backups go only to a place you set up.

On macOS and Windows the engine belongs to the system and can make connections of its own. This was not recorded there.
