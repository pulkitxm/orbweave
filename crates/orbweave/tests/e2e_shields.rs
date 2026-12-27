mod browse;
mod support;

use browse::{Session, eventually};
use orbweave_net::http::{Exchange, Request, Response, Router, Server, ServerConfig};
use serde_json::{Value, json};

const LINK_AFTER_A_LISTED_PARAMETER: &str = if cfg!(target_os = "macos") { "?id=1&ref=home&preference=2" } else { "?id=1&preference=2" };

struct Site {
    server: Server,
}

fn answer(kind: &str, body: impl Into<Vec<u8>>) -> Response {
    Response::new(200).header("Content-Type", kind).header("Access-Control-Allow-Origin", "*").body(body.into())
}

fn html(body: &str) -> Response {
    answer("text/html; charset=utf-8", format!("<!doctype html><title>page</title><body>{body}</body>"))
}

impl Site {
    fn start(pages: &'static [(&'static str, &'static str)]) -> Site {
        let router = Router::new()
            .get("/js/{name}", |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default().to_owned();
                ex.respond(answer("text/javascript", format!("(window.ran = window.ran || []).push({name:?});")))
            })
            .get("/data/{name}", |_req: Request, ex: &mut Exchange<'_>| {
                ex.respond(answer("application/json", r#"{"ads":[1],"items":[{"ad":true,"id":1}]}"#))
            })
            .get("/{name}", move |req: Request, ex: &mut Exchange<'_>| {
                let name = req.param("name").unwrap_or_default();
                let body = pages.iter().find(|(page, _)| *page == name).map_or("<p>plain</p>", |(_, body)| *body);
                ex.respond(html(body))
            });
        Site { server: Server::bind("127.0.0.1:0", ServerConfig::default(), router).expect("the page server") }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.local_addr())
    }

    fn elsewhere(&self, path: &str) -> String {
        self.url(path).replace("127.0.0.1", "localhost")
    }
}

fn shielded(easylist: &'static str, easyprivacy: &'static str) -> Session {
    let session = Session::launch_seeded(|data| {
        let filters = data.join("filters");
        std::fs::create_dir_all(&filters).expect("filters folder");
        std::fs::write(filters.join("easylist.txt"), easylist).expect("list");
        std::fs::write(filters.join("easyprivacy.txt"), easyprivacy).expect("list");
    });
    eventually("the filter lists", || (session.ok("shields.status", json!({}))["ready"] == json!(true)).then_some(()));
    session
}

fn eval(session: &Session, tab: &str, js: &str) -> Value {
    session.ok("evaluate", json!({ "tab": tab, "js": js, "world": "page" }))["value"].clone()
}

fn visit(session: &Session, tab: &str, url: &str) {
    session.ok("navigate", json!({ "tab": tab, "url": url }));
    eventually(url, || (eval(session, tab, "document.readyState + ' ' + location.href") == json!(format!("complete {url}"))).then_some(()));
}

fn settles(session: &Session, tab: &str, what: &str, js: &str, expected: &Value) {
    eventually(what, || {
        let found = eval(session, tab, js);
        (found == *expected).then_some(()).or_else(|| {
            eprintln!("{what}: {found}");
            None
        })
    });
}

const DISPLAYS: &str = "Array.from(document.querySelectorAll('[id]'), (node) => node.id + ':' + getComputedStyle(node).display).join(' ')";

#[test]
fn ordinary_pages_stay_whole_next_to_rules_that_almost_match() {
    const LIST: &str = "||t.co^
||example.com^
||127.0.0.1^*/js/tracker.js
/js/ads.js^
/js/banner-$~script
/js/frame.js$subdocument
/js/other.js$third-party
/js/shop.js$domain=shop.test
/js/deal.js$domain=127.0.0.1|~127.0.0.1
/js/kept.js
@@/js/kept.js$domain=127.0.0.1
/js/gone.js
/js/gone.js$badfilter
/js/(?!x)login.js/
||127.0.0.1^$ping
/article$image
##.ad-banner
##.share-box
127.0.0.1#@#.share-box
localhost###checkout
##.payment:has-text(card)
127.0.0.1###price:has-text(Sponsored)
127.0.0.1##.broken:unknown(1)
";
    const PAGES: &[(&str, &str)] = &[(
        "article",
        "<div id=\"login\" class=\"login-form\">Sign in</div><div id=\"checkout\" class=\"payment\">card</div>
         <div id=\"share\" class=\"share-box\">Share</div><div id=\"price\">Price 10</div><div id=\"broken\" class=\"broken\">x</div>
         <div id=\"ad\" class=\"ad-banner\">ad</div>
         <script src=\"/js/app.js\"></script><script src=\"/js/banner-app.js\"></script><script src=\"/js/frame.js\"></script>
         <script src=\"/js/other.js\"></script><script src=\"/js/shop.js\"></script><script src=\"/js/deal.js\"></script>
         <script src=\"/js/kept.js\"></script><script src=\"/js/gone.js\"></script><script src=\"/js/login.js\"></script>
         <script src=\"/js/ads.json.js\"></script><script src=\"/js/ads.js\"></script><script src=\"/js/tracker.js?v=1\"></script>",
    )];
    let site = Site::start(PAGES);
    let session = shielded(LIST, "||localhost^\n");
    let tab = session.open(&site.url("/article"));
    settles(
        &session,
        &tab,
        "only the named scripts to be missing",
        "document.readyState === 'complete' && (window.ran || []).join(' ')",
        &json!("app.js banner-app.js frame.js other.js shop.js deal.js kept.js gone.js login.js ads.json.js"),
    );
    settles(
        &session,
        &tab,
        "only the named box to be hidden",
        DISPLAYS,
        &json!("login:block checkout:block share:block price:block broken:block ad:none"),
    );
    visit(&session, &tab, &site.elsewhere("/article"));
    assert_eq!(eval(&session, &tab, "document.title"), json!("page"), "a rule for a site's requests does not stop it from opening");
}

#[test]
fn a_listed_policy_holds_on_its_own_pages_only() {
    let site =
        Site::start(&[("article", "<script>window.inline = true;</script><script src=\"/js/app.js\"></script><p id=\"text\">text</p>")]);
    let session = shielded("||127.0.0.1^$csp=script-src 'self'\n", "||never.test^\n");
    let ran = "document.readyState === 'complete' && [window.inline === true, (window.ran || []).join(), document.querySelectorAll('head, meta').length]";
    let tab = session.open(&site.url("/article"));
    settles(&session, &tab, "the policy to stop the inline script", ran, &json!([false, "app.js", 1]));
    visit(&session, &tab, &site.elsewhere("/article"));
    settles(&session, &tab, "another site to run it", ran, &json!([true, "app.js", 1]));
}

#[test]
fn a_page_the_lists_exempt_from_a_policy_runs_its_scripts() {
    const PAGE: &str = "<script>window.inline = true;</script><script src=\"/js/app.js\"></script>";
    const PAGES: &[(&str, &str)] = &[("article", PAGE), ("exempt", PAGE), ("named", PAGE), ("other", PAGE), ("forced", PAGE)];
    let site = Site::start(PAGES);
    let session = shielded(
        "||127.0.0.1^$csp=script-src 'self'\n||127.0.0.1^*/forced^$csp=script-src 'self',important\n",
        "@@||127.0.0.1^*/exempt^$csp\n@@||127.0.0.1^*/named^$csp=script-src 'self'\n@@||127.0.0.1^*/other^$csp=worker-src 'none'\n@@||127.0.0.1^*/forced^$csp\n",
    );
    let ran = "document.readyState === 'complete' && [window.inline === true, (window.ran || []).join()]";
    let tab = session.open(&site.url("/article"));
    for ((name, _), inline) in PAGES.iter().zip([false, true, true, false, false]) {
        visit(&session, &tab, &site.url(&format!("/{name}")));
        settles(&session, &tab, name, ran, &json!([inline, "app.js"]));
    }
}

#[test]
fn a_rule_that_names_the_page_stops_it_until_shields_are_down() {
    let site = Site::start(&[]);
    let session = shielded("||127.0.0.1^*/landing^$document\n||127.0.0.1^\n", "");
    let tab = session.open(&site.url("/other"));
    settles(&session, &tab, "a page only its requests are named for", "document.title", &json!("page"));
    let _ = session.call("navigate", json!({ "tab": tab, "url": site.url("/landing") }));
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_ne!(eval(&session, &tab, "document.title + location.pathname"), json!("page/landing"));
    session.ok("shields.site", json!({ "site": "127.0.0.1", "state": "down" }));
    visit(&session, &tab, &site.url("/landing"));
}

#[test]
fn general_hiding_stops_where_a_list_says_so() {
    const PAGES: &[(&str, &str)] = &[("page", "<p id=\"general\" class=\"ad\">a</p><p id=\"own\" class=\"promo\">b</p>")];
    let site = Site::start(PAGES);
    let session = shielded("##.ad\n127.0.0.1,localhost##.promo\n", "@@||localhost^$generichide\n");
    let tab = session.open(&site.url("/page"));
    settles(&session, &tab, "both rules", DISPLAYS, &json!("general:none own:none"));
    visit(&session, &tab, &site.elsewhere("/page"));
    settles(&session, &tab, "the site's own rule", DISPLAYS, &json!("general:block own:none"));
}

#[test]
fn scripted_selectors_hide_what_they_describe_and_follow_the_page() {
    const LIST: &str = "127.0.0.1##.card:has(.label:has-text(/^sponsored$/i))
127.0.0.1##.tag:has-text(Promoted):upward(section)
127.0.0.1##.box:matches-css(position: fixed)
127.0.0.1##.row:not(:has-text(keep))
127.0.0.1##.head:has-text(Ads) + p
127.0.0.1##.junk:has-text(x):remove()
127.0.0.1##.bar { height: 7px !important; }
127.0.0.1##:xpath(//b[.='buy'])
localhost##.card:has-text(a)
";
    const PAGES: &[(&str, &str)] = &[(
        "page",
        "<div id=\"c1\" class=\"card\"><i class=\"label\">Sponsored</i></div><div id=\"c2\" class=\"card\"><i class=\"label\">Not sponsored</i></div>
         <section id=\"s1\"><div><u class=\"tag\">Promoted</u></div></section><section id=\"s2\"><u class=\"tag\">News</u></section>
         <div id=\"b1\" class=\"box\" style=\"position:fixed\">x</div><div id=\"b2\" class=\"box\">x</div>
         <div id=\"r1\" class=\"row\">drop</div><div id=\"r2\" class=\"row\">keep</div>
         <div id=\"h1\" class=\"head\">Ads</div><p id=\"p1\">ad</p><p id=\"p2\">text</p><div id=\"j1\" class=\"junk\">x</div>
         <div id=\"bar\" class=\"bar\">x</div><div id=\"x1\"><b id=\"x2\">buy</b></div>",
    )];
    let site = Site::start(PAGES);
    let session = shielded(LIST, "");
    let tab = session.open(&site.url("/page"));
    let expected =
        "c1:none c2:block s1:none s2:block b1:none b2:block r1:none r2:block h1:block p1:none p2:block bar:block x1:block x2:none";
    settles(&session, &tab, "the described elements to go", DISPLAYS, &json!(expected));
    assert_eq!(eval(&session, &tab, "getComputedStyle(document.getElementById('bar')).height"), json!("7px"));
    eval(
        &session,
        &tab,
        "document.querySelector('#c2 i').textContent = 'sponsored'; document.querySelector('#c1 i').textContent = 'story'",
    );
    let turned = "[c1, c2].map((node) => getComputedStyle(node).display).join(' ')";
    settles(&session, &tab, "a changed page", turned, &json!("block none"));
    session.ok("shields.site", json!({ "tab": tab, "state": "down" }));
    visit(&session, &tab, &site.url("/page"));
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(eval(&session, &tab, turned), json!("block block"), "Shields down runs no scripted rule");
}

#[test]
fn scriptlets_run_only_on_the_sites_that_ask_for_them() {
    const LIST: &str = "127.0.0.1##+js(set-constant, shop.ads.enabled, false)
127.0.0.1##+js(abort-on-property-read, adBlockDetected)
127.0.0.1##+js(abort-current-script, document.title, popMagic)
127.0.0.1##+js(prevent-setTimeout, showAd, 5)
127.0.0.1##+js(prevent-addEventListener, click, popunder)
127.0.0.1##+js(prevent-fetch, /data\\/beacon/)
127.0.0.1##+js(prevent-xhr, data/xhr)
127.0.0.1##+js(json-prune, ads items.[].ad)
127.0.0.1##+js(remove-attr, onclick, #button)
127.0.0.1##+js(remove-class, locked, body)
127.0.0.1##+js(remove-cookie, track)
127.0.0.1##+js(prevent-window-open, /popup/)
127.0.0.1##+js(set-cookie, consent, accepted)
127.0.0.1##+js(set-local-storage-item, seen, true)
127.0.0.1##+js(not-a-scriptlet)
";
    const PAGES: &[(&str, &str)] = &[(
        "page",
        "<button id=\"button\" onclick=\"window.clicked = 1\">b</button>
         <script>document.cookie = 'track=1'; document.cookie = 'keep=1'; document.body.className = 'locked wide';
         window.shop = { ads: { enabled: true }, name: 'shop' }; window.seen = {};</script>
         <script>window.reached = 'before'; if (window.adBlockDetected === undefined) window.reached = 'after';</script>
         <script>/* popMagic */ document.title = 'popped'; window.popped = true;</script>
         <script>/* fine */ document.title = 'titled';</script>
         <script>setTimeout(function showAd() { seen.ad = true; }, 5); setTimeout(function menu() { seen.menu = true; }, 5);
         document.addEventListener('click', function popunder() { seen.pop = true; });
         document.addEventListener('click', function menu() { seen.click = true; });</script>
         <script>window.done = (async () => {
           const beacon = await (await fetch('/data/beacon')).text();
           const list = await (await fetch('/data/list')).json();
           const xhr = await new Promise((done) => { const x = new XMLHttpRequest(); x.open('GET', '/data/xhr'); x.onload = () => done(x.responseText + x.status); x.send(); });
           await new Promise((done) => setTimeout(done, 50));
           document.getElementById('button').click();
           return JSON.stringify([shop.ads.enabled, shop.name, window.reached, !!window.popped, document.title, seen, beacon, list, xhr,
             !!window.clicked, document.body.className, document.cookie.split('; ').sort(), window.open('/popup'), localStorage.getItem('seen')]);
         })().catch(String).then((text) => { window.result = text; });</script>",
    )];
    let site = Site::start(PAGES);
    let session = shielded(LIST, "");
    let tab = session.open(&site.url("/page"));
    let result = |tab: &str| -> Value {
        let found = eventually("the page's own report", || eval(&session, tab, "window.result || null").as_str().map(str::to_owned));
        serde_json::from_str(&found).unwrap_or_else(|error| panic!("{error}: {found}"))
    };
    assert_eq!(
        result(&tab),
        json!([
            false, "shop", "before", false, "titled", { "menu": true, "click": true }, "", { "items": [{ "id": 1 }] }, "200",
            false, "wide", ["consent=accepted", "keep=1"], null, "true"
        ])
    );
    visit(&session, &tab, &site.elsewhere("/page"));
    let other = result(&tab);
    assert_eq!(
        (&other[0], &other[2], &other[3], &other[7]),
        (&json!(true), &json!("after"), &json!(true), &json!({ "ads": [1], "items": [{ "ad": true, "id": 1 }] })),
        "{other}"
    );
}

fn middle(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

#[test]
#[ignore = "set ORBWEAVE_FILTER_LISTS to a folder with easylist.txt and easyprivacy.txt"]
fn real_lists_cost_each_page_little() {
    const PAGES: &[(&str, &str)] = &[(
        "page",
        "<div id=shop></div><script>
           for (let id = 0; id < 400; id += 1) { const item = document.createElement('div'); item.className = `item card-${id}`; item.id = `item-${id}`; item.textContent = 'orb ' + id; shop.append(item); }
           for (let id = 0; id < 60; id += 1) { const script = document.createElement('script'); script.src = `http://localhost:${location.port}/js/part-${id}.js`; document.body.append(script); }
         </script>",
    )];
    const TIME: &str = "const entry = performance.getEntriesByType('navigation')[0]; return entry.loadEventEnd - entry.startTime";
    let folder = std::path::PathBuf::from(std::env::var("ORBWEAVE_FILTER_LISTS").expect("ORBWEAVE_FILTER_LISTS"));
    let site = Site::start(PAGES);
    for lists in [false, true] {
        let session = Session::launch_seeded(|data| {
            let filters = data.join("filters");
            std::fs::create_dir_all(&filters).expect("filters folder");
            for name in ["easylist.txt", "easyprivacy.txt"].iter().filter(|_| lists) {
                std::fs::copy(folder.join(name), filters.join(name)).expect("list");
            }
        });
        let started = std::time::Instant::now();
        if lists {
            eventually("the filter lists", || (session.ok("shields.status", json!({}))["ready"] == json!(true)).then_some(()));
        }
        let ready = started.elapsed();
        let tab = session.open(&site.url("/page?0"));
        let loads = (1..=25).map(|turn| {
            visit(&session, &tab, &site.url(&format!("/page?{turn}")));
            eval(&session, &tab, TIME).as_f64().expect("a time")
        });
        let load = middle(loads.collect());
        let used = session.ok("perf.metrics", json!({ "tab": tab }));
        let megabytes = used["memory_bytes"].as_f64().unwrap_or_default() / 1048576.0;
        println!(
            "lists {lists}: ready after {ready:?}, page loaded in {load:.0} ms, {megabytes:.0} MB, {} ms of processor time",
            used["cpu_ms"]
        );
    }
}

#[test]
fn a_replaced_script_counts_as_loaded_and_listed_parameters_leave_links() {
    const LIST: &str = "/js/needed.js$script,redirect=noop.js\n/js/blocked.js\n||127.0.0.1^$removeparam=ref\n";
    const PAGES: &[(&str, &str)] = &[(
        "page",
        "<script>window.log = [];</script>
         <script src=\"/js/needed.js\" onload=\"log.push('needed loaded')\" onerror=\"log.push('needed failed')\"></script>
         <script src=\"/js/blocked.js\" onload=\"log.push('blocked loaded')\" onerror=\"log.push('blocked failed')\"></script>
         <a id=\"link\" href=\"/next?id=1&ref=home&preference=2\">next</a>",
    )];
    let site = Site::start(PAGES);
    let session = shielded(LIST, "");
    let tab = session.open(&site.url("/page"));
    settles(&session, &tab, "both scripts", "log.join()", &json!("needed loaded,blocked failed"));
    assert_eq!(eval(&session, &tab, "window.ran === undefined"), json!(true));
    eval(&session, &tab, "document.getElementById('link').click()");
    settles(&session, &tab, "the opened link", "location.search", &json!(LINK_AFTER_A_LISTED_PARAMETER));
}
