use super::*;

const HOST: &str = "^[^:]+://+([^:/]+\\.)?";
const SEPARATOR: &str = "[^a-zA-Z0-9_.%-]";

fn convert(text: &str) -> Conversion {
    Converter::matching(&[text], false).convert(text)
}

fn convert_all(texts: &[&str]) -> Vec<Conversion> {
    let converter = Converter::matching(texts, false);
    texts.iter().map(|text| converter.convert(text)).collect()
}

fn exact(text: &str) -> Conversion {
    let converted = convert(text);
    assert_eq!((converted.report.approximated(), converted.report.skipped()), (0, 0), "{text}: {:?}", converted.report);
    converted
}

fn blocks(converted: &Conversion) -> Vec<Value> {
    converted.network.iter().flatten().filter(|rule| rule["action"]["type"] == "block").map(|rule| rule["trigger"].clone()).collect()
}

fn one(line: &str) -> Value {
    let found = blocks(&exact(line));
    assert_eq!(found.len(), 1, "{line}: {found:?}");
    found[0].clone()
}

fn hiding(converted: &Conversion) -> Vec<(Value, String)> {
    let rules = converted.cosmetic.iter().flatten().filter(|rule| rule["action"]["type"] == "css-display-none");
    rules.map(|rule| (rule["trigger"].clone(), rule["action"]["selector"].as_str().unwrap_or_default().to_owned())).collect()
}

fn dropped(line: &str) -> &'static str {
    let report = convert(line).report;
    report.dropped.keys().next().copied().unwrap_or_else(|| panic!("{line} was applied"))
}

fn steps(line: &str) -> Value {
    let pages = exact(line).pages;
    assert_eq!(pages.hiding.len(), 1, "{line}");
    pages.hiding[0]["steps"].clone()
}

#[test]
fn addresses_become_filters_that_end_where_the_rule_ends() {
    let filters = |pattern: &str| address_filters(pattern).expect(pattern);
    assert_eq!(filters("||t.co^"), [format!("{HOST}t\\.co[/:]")]);
    assert_eq!(filters("||ads.example.com"), [format!("{HOST}ads\\.example\\.com")]);
    assert_eq!(filters("||a.test/ad^x"), [format!("{HOST}a\\.test/ad{SEPARATOR}x")]);
    assert_eq!(filters("/ad.js^"), [format!("/ad\\.js{SEPARATOR}"), "/ad\\.js$".to_owned()]);
    assert_eq!(filters("|https://a.test/x.js|"), ["^https://a\\.test/x\\.js$"]);
    assert_eq!(filters("/banner/*/img*"), ["/banner/.*/img"]);
    assert_eq!(filters("*/pixel?a=$b"), ["/pixel\\?a=\\$b"]);
    assert!(address_filters("||ü.test^").is_err() && address_filters("|*").is_err());
}

#[test]
fn regular_expressions_are_spelled_out_for_the_engine() {
    let filters = |pattern: &str| address_filters(pattern).expect(pattern);
    assert_eq!(filters(r"/ads[0-9]+\.js/"), [r"ads[0-9]+\.js"]);
    assert_eq!(filters(r"/^https?:\/\/(35|104)\.\d{1,3}\//"), ["^https?://35\\.[0-9][0-9]?[0-9]?/", "^https?://104\\.[0-9][0-9]?[0-9]?/"]);
    assert_eq!(filters(r"/\/[a-f\d]{3,}x$/"), ["/[a-f0-9][a-f0-9][a-f0-9][a-f0-9]*x$"]);
    assert_eq!(filters(r"/a(?:bc)?d.*/"), ["ad", "abcd"]);
    assert_eq!(filters(r"/^.*track\w/"), ["track[a-zA-Z0-9_]"]);
    for broken in
        [r"/a(?!b)/", r"/\bad/", r"/(ab)+/", "/a(b/", "/a|^/", "/.*/", "/[a/", r"/(a|b|c)(a|b|c)(a|b|c)(a|b|c)/", "/a^b/", r"/a{300}/"]
    {
        assert!(address_filters(broken).is_err(), "{broken}");
    }
}

#[test]
fn long_runs_of_any_character_are_tied_to_the_start_or_refused() {
    let dots = ".".repeat(100);
    let tied = address_filters(r"/(https?:\/\/)104\.154\..{100,}/").expect("tied to the start");
    assert_eq!(tied, [format!(r"^https?://104\.154\.{dots}")]);
    assert_eq!(address_filters("/^https:.{100}/").expect("already tied"), [format!("^https:{dots}")]);
    assert_eq!(address_filters("/ads.{3,}x/").expect("a short run"), ["ads....*x"]);
    for costly in ["/ads.{100,}/", "/ads[^x]{40}/", "/https?:.*ads.{100}/", "/^http.+ads.{0,60}x/"] {
        assert!(address_filters(costly).is_err(), "{costly}");
    }
}

#[test]
fn request_types_become_engine_types() {
    let rule = one("||t.test^$script,third-party,domain=a.test");
    assert_eq!(rule["resource-type"], json!(["script"]));
    assert_eq!(rule["load-type"], json!(["third-party"]));
    assert_eq!(rule["if-domain"], json!(["*a.test"]));
    assert_eq!(one("||t.test^$xhr,1p")["resource-type"], json!(["fetch"]));
    assert_eq!(one("||t.test^$popup")["resource-type"], json!(["popup"]));
    assert_eq!(one("||t.test^$subdocument")["load-context"], json!(["child-frame"]));
    assert_eq!(one("||t.test^$document")["load-context"], json!(["top-frame"]));
    assert!(one("||t.test^").get("resource-type").is_none());
    let left = blocks(&exact("||t.test^$~image,~script"));
    assert_eq!(left.len(), 2);
    let types = left[0]["resource-type"].as_array().expect("types");
    assert!(types.contains(&json!("font")) && !types.contains(&json!("image")) && !types.contains(&json!("popup")));
    assert!(!types.contains(&json!("document")), "frames have a rule of their own");
    assert_eq!(left[1]["load-context"], json!(["child-frame"]));
    let mixed = blocks(&exact("||t.test^$script,subdocument"));
    assert_eq!((&mixed[0]["resource-type"], &mixed[1]["load-context"]), (&json!(["script"]), &json!(["child-frame"])));
}

#[test]
fn only_a_rule_that_names_pages_can_block_one() {
    let converted = exact("||ads.test^\n@@||ads.test/ok^\n||bad.test^$document,popup\n@@||bad.test/ok^$popup");
    assert_eq!(converted.network.len(), 2);
    let requests = &converted.network[0];
    assert_eq!(requests.first().map(|rule| &rule["action"]["type"]), Some(&json!("block")));
    let guard = &requests[requests.len() - 2..];
    assert_eq!(guard[0]["trigger"], json!({ "url-filter": ".*", "resource-type": ["document"], "load-context": ["top-frame"] }));
    assert_eq!(guard[1]["trigger"], json!({ "url-filter": ".*", "resource-type": ["popup"] }));
    assert!(guard.iter().all(|rule| rule["action"]["type"] == "ignore-previous-rules"));
    let pages = &converted.network[1];
    assert!(pages.iter().all(|rule| rule["trigger"]["url-filter"].as_str().is_some_and(|filter| filter.contains("bad"))));
    assert_eq!(pages.last().map(|rule| &rule["action"]["type"]), Some(&json!("ignore-previous-rules")));
}

#[test]
fn exceptions_reach_every_list_and_important_rules_come_after_them() {
    let lists = convert_all(&[
        "||a.test^\n||b.test^$important",
        "||c.test^\n@@||a.test/ok$script\n@@||site.test^$document\n@@||shop.test/pay$document",
    ]);
    for list in &lists {
        let rules = &list.network[0];
        let at = |wanted: &str| {
            rules.iter().position(|rule| rule["trigger"]["url-filter"].as_str().is_some_and(|filter| filter.contains(wanted)))
        };
        let exception = at("a\\.test/ok").expect("the exception");
        assert_eq!(rules[exception]["action"]["type"], "ignore-previous-rules");
        assert!(at("b\\.test").is_none_or(|important| important > exception));
        assert_eq!(rules[rules.len() - 2]["trigger"]["if-domain"], json!(["*site.test"]));
        assert_eq!(rules[rules.len() - 1]["trigger"]["if-top-url"], json!([format!("{HOST}shop\\.test/pay")]));
    }
}

#[test]
fn a_cancelled_rule_is_gone_from_every_list() {
    let lists = convert_all(&["||a.test^$script,3p\n||b.test^", "||a.test^$third-party,badfilter,script"]);
    assert_eq!(blocks(&lists[0]).len(), 1);
    assert_eq!(lists.iter().map(|list| list.report.skipped()).sum::<usize>(), 0);
    assert_eq!(blocks(&convert("||a.test^$script\n||a.test^$badfilter")).len(), 1, "another rule for the same address stays");
}

#[test]
fn sites_that_leave_out_a_subdomain_never_block_there() {
    let converted = convert("||t.test^$script,domain=a.test|~b.a.test");
    assert_eq!(converted.report.approximated(), 1);
    let rules = &converted.network[0];
    assert_eq!((&rules[0]["trigger"]["if-domain"], &rules[0]["action"]["type"]), (&json!(["*a.test"]), &json!("block")));
    assert_eq!((&rules[1]["trigger"]["if-domain"], &rules[1]["action"]["type"]), (&json!(["*b.a.test"]), &json!("ignore-previous-rules")));
    for line in [
        "||t.test^$script,important,domain=a.test|~b.a.test",
        "||t.test^$popup,domain=a.test|~b.a.test",
        "||t.test^$document,domain=a.test|~b.a.test",
    ] {
        let rules = convert(line).network.concat();
        let block = rules.iter().position(|rule| rule["action"]["type"] == "block").expect(line);
        let (block, ignore) = (&rules[block], &rules[block + 1]);
        assert_eq!((&ignore["trigger"]["if-domain"], &ignore["action"]["type"]), (&json!(["*b.a.test"]), &json!("ignore-previous-rules")));
        assert_eq!(block["trigger"]["resource-type"], ignore["trigger"]["resource-type"], "{line}");
    }
    assert!(one("||t.test^$domain=a.test|~other.test").get("unless-domain").is_none());
    assert_eq!(one("||t.test^$domain=~a.test")["unless-domain"], json!(["*a.test"]));
    let entity = blocks(&exact("||t.test^$domain=a.test|shop.*"));
    assert_eq!(entity[0]["if-domain"], json!(["*a.test"]));
    let tops = entity[1]["if-top-url"].as_array().expect("addresses");
    assert!(
        tops.contains(&json!(format!("{HOST}shop\\.[a-z]+[/:]"))) && tops.contains(&json!(format!("{HOST}shop\\.co\\.[a-z][a-z][/:]")))
    );
}

#[test]
fn sites_are_looked_up_in_the_frame_that_asks_where_the_engine_can() {
    let rules = |line: &str| {
        let list = Converter::matching(&[line], true).convert(line).network.concat();
        let named =
            list.into_iter().filter(|rule| rule["trigger"]["url-filter"].as_str().is_some_and(|filter| filter.contains("t\\.test")));
        named
            .map(|rule| {
                let trigger = &rule["trigger"];
                let key = ["if-domain", "unless-domain", "if-frame-url"].into_iter().find(|key| trigger.get(key).is_some());
                let place = key.map(|key| format!("{key} {}", trigger[key][0].as_str().unwrap_or_default()));
                (
                    rule["action"]["type"].as_str().unwrap_or_default().to_owned(),
                    place.unwrap_or_default(),
                    trigger["resource-type"].clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let (block, ignore) = ("block".to_owned(), "ignore-previous-rules".to_owned());
    let frame = |site: &str| format!("if-frame-url {HOST}{site}[/:]");
    let script = json!(["script"]);
    let own = [(block.clone(), "if-domain *a.test".to_owned(), script.clone()), (block.clone(), frame("a\\.test"), script.clone())];
    assert_eq!(rules("||t.test^$script,domain=a.test"), own);
    let allowed = own.map(|(_, place, kinds)| (ignore.clone(), place, kinds));
    assert_eq!(rules("||t.test^$script\n@@||t.test^$script,domain=a.test")[1..], allowed);
    let others = [(block.clone(), "unless-domain *a.test".to_owned(), script.clone()), (ignore, frame("a\\.test"), script)];
    assert_eq!(rules("||t.test^$script,domain=~a.test"), others);
    assert_eq!(rules("||t.test^$script,important,domain=~a.test"), others[..1]);
    let whole = rules("||t.test^$domain=a.test");
    assert!(whole[0].2.is_null() && whole[1].2.as_array().is_some_and(|kinds| !kinds.contains(&json!("document"))), "{whole:?}");
    assert_eq!(rules("||t.test^$subdocument,domain=a.test").len(), 1, "a frame is named by the page that holds it");
}

#[test]
fn page_policies_are_handed_to_the_page_scripts() {
    let policies = exact("||a.test^$csp=script-src 'self' https://x.test/\n$csp=worker-src 'none',domain=b.test").pages.policies;
    assert_eq!(policies[0]["policy"], "script-src 'self' https://x.test/");
    assert_eq!(policies[0]["filters"], json!([format!("{HOST}a\\.test[/:]")]));
    assert_eq!((&policies[1]["policy"], &policies[1]["in"]), (&json!("worker-src 'none'"), &json!(["b.test"])));
}

#[test]
fn policy_exceptions_reach_the_page_scripts_of_every_list() {
    let blocking = "||a.test^$csp=script-src 'self'\n||b.test^$csp=script-src 'self',important";
    let allowing = "@@||a.test/shop^$csp\n@@||a.test^$csp=script-src 'self',domain=~c.test\n@@||a.test^$csp,1p";
    let converter = Converter::matching(&[blocking, allowing], false);
    let pages = converter.convert(blocking).pages;
    assert_eq!((&pages.policies[0]["important"], &pages.policies[1]["important"]), (&json!(null), &json!(true)));
    let whole = json!([format!("{HOST}a\\.test[/:]")]);
    assert_eq!(
        pages.policies_off,
        [
            json!({ "policy": "", "filters": pages.policies_off[0]["filters"] }),
            json!({ "policy": "script-src 'self'", "filters": whole, "out": ["c.test"] }),
            json!({ "policy": "", "filters": whole }),
        ]
    );
    let report = converter.convert(allowing).report;
    assert_eq!((report.exact, report.approximated(), report.skipped()), (2, 1, 0));
}

#[test]
fn unsupported_rules_are_dropped_with_a_reason() {
    for (line, reason) in [
        ("/ads(?=x)/", "regular expression the engine cannot run"),
        ("||a.test^$csp", "content security policy without a value"),
        ("||a.test^$method=post", "request methods"),
        ("||a.test^$denyallow=b.test,domain=c.test", "denyallow"),
        ("||a.test^$object", "plug-in requests"),
        ("||ü.test^", "address outside ASCII"),
        ("*", "matches every address"),
        ("||a.test^$removeparam=~id", "address parameters left in place"),
        ("a.test##^script:has-text(ad)", "rewritten pages"),
        ("a.test##+js(rewrite-everything)", "scriptlet orbweave does not have"),
        ("a.test##+js(set-constant, x)", "scriptlet without its arguments"),
        ("a.test#%#window.x = 1", "scripts written for another blocker"),
        ("a.test##.x { background: url(https://t.test/) }", "added styles that load or escape"),
        ("##p:has-text(ad)", "scripted rule without a site"),
        ("a.test##.x:nope(1)", "selector the engine does not know"),
    ] {
        assert_eq!(dropped(line), reason, "{line}");
    }
    assert_eq!(convert("! comment\n[Adblock Plus 2.0]\n\n# note\n").report.total(), 0);
}

#[test]
fn options_are_told_apart_from_addresses_with_a_dollar_sign() {
    assert_eq!(one("/pay$total/x")["url-filter"], "/pay\\$total/x");
    assert_eq!(one("/pay$total$script")["resource-type"], json!(["script"]));
    assert_eq!(one(r"/x\.js$/$script")["url-filter"], r"x\.js$");
}

#[test]
fn hiding_rules_group_by_site_and_respect_their_exceptions() {
    let converted = exact(
        "##.ad\n###sponsor\n##.gone\n#@#.gone\nshop.test#@#.ad\nnews.test,m.news.test##.promo\nnews.test##.top\nm.news.test#@#.top\n~old.test##.late\nlone.test##.box\nlone.test#@#.box",
    );
    let rules = hiding(&converted);
    let find = |selector: &str| rules.iter().filter(|(_, found)| found == selector).map(|(trigger, _)| trigger.clone()).collect::<Vec<_>>();
    assert_eq!(find("#sponsor"), [json!({ "url-filter": ".*" })]);
    assert_eq!(find(".ad"), [json!({ "url-filter": ".*", "unless-domain": ["*shop.test"] })]);
    assert_eq!(find(".promo"), [json!({ "url-filter": ".*", "if-domain": ["*m.news.test", "*news.test"] })]);
    assert_eq!(find(".top"), [json!({ "url-filter": format!("{HOST}news\\.test[/:]"), "unless-domain": ["*m.news.test"] })]);
    assert_eq!(find(".late"), [json!({ "url-filter": ".*", "unless-domain": ["*old.test"] })]);
    assert!(find(".gone").is_empty() && find(".box").is_empty());
}

#[test]
fn hiding_exceptions_cover_general_rules_or_all_of_them() {
    let converted = exact("##.ad\nnews.test##.promo\n@@||a.test^$generichide\n@@||b.test^$elemhide");
    let sites = |list: &[Value]| -> Vec<Value> {
        list.iter()
            .filter(|rule| rule["action"]["type"] != "css-display-none")
            .map(|rule| rule["trigger"]["if-domain"][0].clone())
            .collect()
    };
    assert_eq!(converted.cosmetic.len(), 2);
    assert_eq!(sites(&converted.cosmetic[0]), [json!("*a.test"), json!("*b.test")]);
    assert_eq!(sites(&converted.cosmetic[1]), [json!("*b.test")]);
    assert_eq!(converted.pages.hiding_off.len(), 1);
    assert!(converted.pages.scripts_off.is_empty());
}

#[test]
fn selectors_are_accepted_only_when_an_engine_reads_them() {
    for selector in [
        "div.ad:not(.keep) > a:nth-child(2n + 1)",
        r#"a[href^="https://ads.test/"]"#,
        r#"[data-x="a:b, (c]"] + p"#,
        "div:has(> .ad, p:hover)",
        r".w-1\/2",
        "a:is(.x, [title]):first-child",
        "p::after",
        ".日本",
    ] {
        assert_eq!(hiding(&exact(&format!("##{selector}"))).len(), 1, "{selector}");
    }
    for selector in [
        "div:unknown",
        "p::part(x)",
        "div >",
        "> div",
        ".1a",
        "a[",
        "a[=x]",
        "a[x=1y]",
        "a:not()",
        "a,",
        "div:has(p:has(b))x{}",
        "a))",
        "div:nth-child(x)",
        "a b:is(> c)",
        "@media",
        "a > > b",
        r#"[a="b]"#,
        "a:has(::before)",
    ] {
        assert!(convert(&format!("##{selector}")).report.skipped() == 1, "{selector}");
    }
}

#[test]
fn scripted_selectors_become_steps() {
    assert_eq!(steps("a.test#?#div.x:has-text(Ad: \"now\") > p"), json!([["css", "div.x"], ["text", "Ad: \"now\""], ["css", " > p"]]));
    assert_eq!(steps("a.test##p:has-text(/ad(s|\\))/i):upward(2)"), json!([["css", "p"], ["text", "/ad(s|\\))/i"], ["up", 2]]));
    assert_eq!(steps("a.test##p:upward(.card:not(.x))"), json!([["css", "p"], ["up", ".card:not(.x)"]]));
    assert_eq!(steps("a.test##b:matches-css-before(content: \"Ad\")"), json!([["css", "b"], ["style", "content", "\"Ad\"", "::before"]]));
    assert_eq!(
        steps("a.test#?#li:-abp-has(span:-abp-contains(Ad)):not(:has-text(x))"),
        json!([["css", "li"], ["has", [[["css", "span"], ["text", "Ad"]]]], ["not", [[["text", "x"]]]]])
    );
    assert_eq!(steps("a.test##:xpath(//b[.='Ad'])"), json!([["xpath", "//b[.='Ad']"]]));
    assert_eq!(hiding(&exact("a.test#?#li:-abp-has(> span)"))[0].1, "li:has(> span)", "the engine can do this one alone");
    let pages =
        exact("a.test##.x:has-text(Ad):remove()\na.test##.nav { top: 0 !important; }\nb.a.test#@#.nav { top: 0 !important; }").pages;
    assert_eq!(pages.hiding[0], json!({ "steps": [["css", ".x"], ["text", "Ad"]], "act": "remove", "in": ["a.test"] }));
    assert_eq!(pages.hiding[1]["act"], json!({ "style": "top: 0 !important;" }));
    assert_eq!(pages.hiding[1]["out"], json!(["b.a.test"]));
}

#[test]
fn scriptlets_keep_one_name_and_their_arguments() {
    let calls = |text: &str| -> Vec<Value> { exact(text).pages.scripts.iter().map(|entry| entry["call"].clone()).collect() };
    assert_eq!(calls("a.test##+js(set, a.b, 'x, y')"), [json!(["set-constant", "a.b", "x, y"])]);
    assert_eq!(calls("a.test##+js(nostif.js, /a\\,b/, 500)"), [json!(["prevent-setTimeout", "/a,b/", "500"])]);
    assert_eq!(
        calls("a.test##+js(aopr, x)\na.test##+js(aopr, y)\na.test#@#+js(abort-on-property-read, x)"),
        [json!(["abort-on-property-read", "y"])]
    );
    assert!(calls("a.test##+js(aopr, x)\na.test#@#+js()").is_empty() && calls("a.test##+js(aopr, x)\n#@#+js()").is_empty());
    assert_eq!(
        calls("a.test#$#abort-on-property-read x.y; override-property-read z 'a b'"),
        [json!(["abort-on-property-read", "x.y"]), json!(["set-constant", "z", "a b"])]
    );
    assert_eq!(
        steps("a.test#$#hide-if-contains Ad li.x '.f > .m'"),
        json!([["css", "li.x"], ["has", [[["css", ".f > .m"], ["text", "Ad"]]]]])
    );
}

#[test]
fn replacements_and_parameters_are_handed_to_the_page_scripts() {
    let converted = convert(
        "||a.test/x.js$script,redirect=noop.js:100,domain=b.test\n||a.test/y.js$script,redirect=noop.js,xhr\n||c.test/z$rewrite=abp-resource:blank-text",
    );
    assert_eq!(converted.report.approximated(), 3);
    assert_eq!(converted.network[0][0]["action"], json!({ "type": "block", "neutral": "js" }));
    assert_eq!(converted.pages.neutral.len(), 2);
    assert_eq!(converted.pages.neutral[0]["tags"], json!(["SCRIPT"]));
    assert_eq!(converted.pages.neutral[0]["in"], json!(["b.test"]));
    let only = exact("||a.test/x.js$script,redirect-rule=noop.js");
    assert!(blocks(&only).is_empty() && only.pages.neutral.len() == 1);
    let parameters = exact("||a.test^$removeparam=ref\n$removeparam=/^x_/,domain=b.test").pages.parameters;
    assert_eq!(parameters[0], json!({ "name": "ref", "filters": [format!("{HOST}a\\.test[/:]")] }));
    assert_eq!(parameters[1], json!({ "name": "/^x_/", "filters": [".*"], "in": ["b.test"] }));
}

#[test]
fn large_lists_split_and_repeat_exceptions_in_every_part() {
    let mut text: String = (0..MAX_RULES_PER_LIST + 10).map(|index| format!("||ad{index}.test^\n")).collect();
    text.push_str("@@||ok.test^\n");
    let lists = convert(&text).network;
    assert_eq!(lists.len(), 2);
    assert!(lists.iter().all(|list| list.len() <= MAX_RULES_PER_LIST));
    let ok = json!(format!("{HOST}ok\\.test[/:]"));
    assert!(lists.iter().all(|list| list.iter().any(|rule| rule["trigger"]["url-filter"] == ok)));
}
