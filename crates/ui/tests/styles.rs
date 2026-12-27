use std::collections::BTreeMap;

type Rgb = [f64; 3];

const SHEETS: [&str; 7] = ["tokens.css", "pages.css", "ui.css", "settings.css", "library.css", "start.css", "tasks.css"];
const STEPS: [f64; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];
const TEXT: f64 = 4.5;
const SHAPE: f64 = 3.0;

fn sheet(name: &str) -> &'static str {
    std::str::from_utf8(orbweave_ui::asset(name).expect("sheet is served").1).expect("utf-8")
}

fn body_after<'a>(css: &'a str, start: &str) -> &'a str {
    let open = css.find(start).unwrap_or_else(|| panic!("{start} is missing")) + start.len();
    let mut depth = 1;
    for (at, letter) in css[open..].char_indices() {
        depth += match letter {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        if depth == 0 {
            return &css[open..open + at];
        }
    }
    panic!("{start} does not end");
}

fn tokens(body: &str) -> BTreeMap<String, String> {
    body.split(';')
        .filter_map(|line| line.trim().rsplit('{').next().unwrap_or_default().trim().split_once(':'))
        .filter(|(name, _)| name.starts_with("--"))
        .map(|(name, value)| (name.to_owned(), value.trim().to_owned()))
        .collect()
}

fn look(dark: bool) -> BTreeMap<String, String> {
    let mut all = tokens(body_after(sheet("tokens.css"), ":root {"));
    all.extend(tokens(body_after(sheet("ui.css"), "#app {")));
    if dark {
        let media = "@media (prefers-color-scheme: dark) {";
        all.extend(tokens(body_after(sheet("tokens.css"), media)));
        all.extend(tokens(body_after(sheet("ui.css"), media)));
    }
    all
}

fn color(look: &BTreeMap<String, String>, name: &str) -> (Rgb, f64) {
    let value = &look[name];
    if let Some(hex) = value.strip_prefix('#') {
        let part = |at: usize| f64::from(u8::from_str_radix(&hex[at..at + 2], 16).expect("hex color")) / 255.0;
        return ([part(0), part(2), part(4)], 1.0);
    }
    let inner = value.strip_prefix("rgb(").and_then(|rest| rest.strip_suffix(')')).unwrap_or_else(|| panic!("{name} is {value}"));
    let (channels, alpha) = inner.split_once('/').expect("alpha");
    let mut rgb = channels.split_whitespace().map(|part| part.parse::<f64>().expect("channel") / 255.0);
    let mut next = || rgb.next().expect("three channels");
    ([next(), next(), next()], alpha.trim().parse().expect("alpha"))
}

fn linear(channel: f64) -> f64 {
    if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
}

fn encoded(channel: f64) -> f64 {
    let channel = channel.clamp(0.0, 1.0);
    if channel <= 0.003_130_8 { channel * 12.92 } else { 1.055 * channel.powf(1.0 / 2.4) - 0.055 }
}

fn oklab([r, g, b]: Rgb) -> Rgb {
    let (r, g, b) = (linear(r), linear(g), linear(b));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

fn from_oklab([l, a, b]: Rgb) -> Rgb {
    let x = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let y = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let z = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        encoded(4.076_741_662_1 * x - 3.307_711_591_3 * y + 0.230_969_929_2 * z),
        encoded(-1.268_438_004_6 * x + 2.609_757_401_1 * y - 0.341_319_396_5 * z),
        encoded(-0.004_196_086_3 * x - 0.703_418_614_7 * y + 1.707_614_701 * z),
    ]
}

fn blend(top: Rgb, amount: f64, under: Rgb) -> Rgb {
    std::array::from_fn(|at| top[at] * amount + under[at] * (1.0 - amount))
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let light = |[r, g, b]: Rgb| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b) + 0.05;
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

fn tints(look: &BTreeMap<String, String>) -> Vec<Rgb> {
    let share: f64 = look["--space-tint"].trim_end_matches('%').parse::<f64>().expect("percent") / 100.0;
    let surface = oklab(color(look, "--surface").0);
    let mut all = Vec::new();
    for r in STEPS {
        for g in STEPS {
            for b in STEPS {
                all.push(from_oklab(blend(oklab([r, g, b]), share, surface)));
            }
        }
    }
    all
}

fn check(look: &BTreeMap<String, String>, place: &str, grounds: &[Rgb], needed: f64, names: &[&str]) {
    for name in names {
        let ink = color(look, name).0;
        let worst = grounds.iter().map(|ground| contrast(ink, *ground)).fold(f64::INFINITY, f64::min);
        assert!(worst >= needed, "{name} on {place} is {worst:.2}, needs {needed}");
    }
}

#[test]
fn sidebar_text_is_readable_on_every_space_color() {
    for dark in [false, true] {
        let look = look(dark);
        let tints = tints(&look);
        let filled = |name: &str| -> Vec<Rgb> {
            let (fill, alpha) = color(&look, name);
            tints.iter().map(|tint| blend(fill, alpha, *tint)).collect()
        };
        let folders: Vec<&str> = look.keys().filter(|name| name.starts_with("--folder-")).map(String::as_str).collect();
        assert_eq!(folders.len(), 9);
        check(&look, "the tint", &tints, TEXT, &["--text", "--text-secondary", "--text-quiet"]);
        check(&look, "the tint", &tints, SHAPE, &folders);
        check(&look, "the tint", &tints, SHAPE, &["--focus-ring"]);
        for fill in ["--control", "--control-hover"] {
            check(&look, fill, &filled(fill), TEXT, &["--text", "--text-quiet", "--warn-text", "--danger-text"]);
        }
        check(&look, "--control", &filled("--control"), SHAPE, &["--focus-ring", "--text-secondary"]);
        check(&look, "--tab-on", &filled("--tab-on"), TEXT, &["--text"]);
        check(&look, "--tab-on", &filled("--tab-on"), SHAPE, &["--text-secondary"]);
    }
}

#[test]
fn text_on_plain_surfaces_is_readable() {
    for dark in [false, true] {
        let look = look(dark);
        let plain = |name: &str| vec![color(&look, name).0];
        for ground in ["--bg", "--surface", "--surface-raised"] {
            check(
                &look,
                ground,
                &plain(ground),
                TEXT,
                &["--text", "--text-secondary", "--text-tertiary", "--link", "--danger", "--ok", "--info"],
            );
            check(&look, ground, &plain(ground), SHAPE, &["--border-control", "--focus-ring"]);
            let (fill, alpha) = color(&look, "--control-hover");
            check(
                &look,
                "a hovered control",
                &[blend(fill, alpha, color(&look, ground).0)],
                TEXT,
                &["--text", "--text-quiet", "--danger-text"],
            );
        }
        let white = color(&tokens(body_after(sheet("tokens.css"), ":root {")), "--accent-text").0;
        for fill in ["--accent", "--accent-hover"] {
            assert!(contrast(white, color(&look, fill).0) >= TEXT, "{fill}");
        }
    }
}

#[test]
fn the_page_of_a_failed_load_has_the_colors_of_the_built_in_pages() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../platform/src/failure.css");
    let css = std::fs::read_to_string(path).expect("the style of the failure page");
    for (dark, start) in [(false, ":root {"), (true, "@media (prefers-color-scheme: dark) {")] {
        let shared = look(dark);
        let own = tokens(body_after(&css, start));
        assert!(own.len() > 4, "{start}");
        for (name, value) in own {
            assert_eq!(Some(&value), shared.get(&name), "{name} in {start}");
        }
    }
}

#[test]
fn only_transform_and_opacity_move() {
    for name in SHEETS {
        let css = sheet(name);
        assert!(!css.contains("@keyframes") && !css.contains("animation-name"), "{name} loops");
        for (at, _) in css.match_indices("transition") {
            let rule = &css[at..at + css[at..].find(';').expect("rule ends")];
            let Some((_, value)) = rule.split_once(':') else {
                continue;
            };
            for part in value.replace("!important", "").split(", ") {
                let property = part.split_whitespace().next().expect("a property");
                assert!(["none", "transform", "opacity", "visibility"].contains(&property), "{name} animates {property}");
            }
        }
    }
}

#[test]
fn high_contrast_keeps_focus_and_matches_visible() {
    let more = body_after(sheet("ui.css"), "@media (prefers-contrast: more) {");
    assert!(more.contains(".space-btn[aria-current=\"true\"]:not(:focus-visible)"), "the edge of the current Space hides its focus");
    let forced = body_after(sheet("ui.css"), "@media (forced-colors: active) {");
    assert!(body_after(forced, "\n  .result mark {").contains("color: CanvasText"), "letters that match a search have no color");
}

#[test]
fn a_hidden_outline_is_always_replaced() {
    let expected = [
        ("tokens.css", ":focus"),
        ("ui.css", ".url-input:focus-visible"),
        ("ui.css", ".row:is(.row-tab, .row-folder):focus-visible"),
        ("ui.css", ".peek-card:focus-visible"),
        ("ui.css", ".palette-field:focus-visible"),
        ("ui.css", ".menu-item:focus-visible"),
        ("pages.css", "h2[tabindex=\"-1\"]:focus"),
    ];
    let mut found = Vec::new();
    for name in SHEETS {
        let css = sheet(name);
        for (at, _) in css.match_indices("outline: none") {
            let open = css[..at].rfind('{').expect("inside a rule");
            let start = css[..open].rfind('}').map_or(0, |end| end + 1);
            found.push((name, css[start..open].trim()));
        }
    }
    found.sort_unstable();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected);
    for replacement in [".url-pill:has(.url-input:focus) {", ".row:is(.row-tab, .row-folder):focus-visible {", ".menu-item:focus-visible {"]
    {
        let rule = body_after(sheet("ui.css"), replacement);
        assert!(["outline: 2px", "box-shadow", "background"].iter().any(|mark| rule.contains(mark)), "{replacement}");
    }
}
