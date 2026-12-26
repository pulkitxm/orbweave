use orbweave_core::Theme;
use serde_json::Value;
use std::ops::RangeInclusive;

const EXTENDED_RANGE: RangeInclusive<f64> = -1.0..=2.0;

fn hex(color: &Value) -> Option<String> {
    if color.get("alpha").and_then(Value::as_f64).is_some_and(|alpha| alpha <= 0.0) {
        return None;
    }
    let mut out = String::from("#");
    for name in ["red", "green", "blue"] {
        let component = color.get(name)?.as_f64().filter(|c| EXTENDED_RANGE.contains(c))?;
        out.push_str(&format!("{:02x}", (component.clamp(0.0, 1.0) * 255.0).round() as u8));
    }
    Some(out)
}

fn colors(list: &Value) -> Vec<String> {
    list.as_array().into_iter().flatten().filter_map(hex).collect()
}

fn find<'a, T>(value: &'a Value, pick: &impl Fn(&'a Value) -> Option<T>) -> Option<T> {
    pick(value).or_else(|| match value {
        Value::Object(fields) => fields.values().find_map(|field| find(field, pick)),
        Value::Array(items) => items.iter().find_map(|item| find(item, pick)),
        _ => None,
    })
}

fn gradient(style: &Value) -> Option<Theme> {
    let base = colors(style.get("baseColors")?);
    let color = base.first()?.clone();
    let overlay = style.get("overlayColors").map(colors).unwrap_or_default();
    let accent = base.into_iter().skip(1).chain(overlay.into_iter().rev()).find(|other| *other != color);
    Some(Theme { color, accent })
}

fn flat(color: &Value) -> Option<Theme> {
    Some(Theme { color: hex(color)?, accent: None })
}

pub fn theme(space: &Value) -> Option<Theme> {
    let window = space.get("customInfo")?.get("windowTheme")?;
    let background = window.get("background").unwrap_or(window);
    let by_appearance = background.get("appearanceBased");
    let styles = [by_appearance.and_then(|a| a.get("light")), by_appearance.and_then(|a| a.get("dark")), background.get("single")];
    styles
        .into_iter()
        .flatten()
        .find_map(|style| find(style, &gradient).or_else(|| find(style, &flat)))
        .or_else(|| find(window, &gradient))
        .or_else(|| find(window, &|value| flat(value.get("midTone")?)))
        .or_else(|| find(window, &flat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rgb(red: f64, green: f64, blue: f64) -> Value {
        json!({ "red": red, "green": green, "blue": blue, "alpha": 1, "colorSpace": "extendedSRGB" })
    }

    fn blended(base: Vec<Value>, overlay: Vec<Value>) -> Value {
        json!({ "isVibrant": true, "style": { "color": { "_0": { "blendedGradient": { "_0": {
            "baseColors": base, "overlayColors": overlay, "modifiers": { "intensityFactor": 0.5, "noiseFactor": 0.3 }
        } } } } } })
    }

    fn solid(color: Value) -> Value {
        json!({ "style": { "color": { "_0": { "blendedSingleColor": { "_0": { "color": color } } } } } })
    }

    fn read(window: Value) -> Option<(String, Option<String>)> {
        theme(&json!({ "customInfo": { "windowTheme": window } })).map(|t| (t.color, t.accent))
    }

    fn themed(color: &str, accent: Option<&str>) -> Option<(String, Option<String>)> {
        Some((color.to_owned(), accent.map(str::to_owned)))
    }

    #[test]
    fn gradients_give_color_and_accent() {
        let window = |base, overlay| json!({ "background": { "single": { "_0": blended(base, overlay) } } });
        let clear = json!({ "red": 0, "green": 0, "blue": 0, "alpha": 0 });
        let two = window(vec![rgb(1.02, 0.5, -0.23), rgb(0.0, 0.2, 1.0)], vec![]);
        assert_eq!(read(two), themed("#ff8000", Some("#0033ff")));
        let overlaid = window(vec![rgb(1.0, 0.0, 0.0)], vec![clear, rgb(0.0, 1.0, 0.0)]);
        assert_eq!(read(overlaid), themed("#ff0000", Some("#00ff00")));
        let same = window(vec![rgb(1.0, 0.0, 0.0), rgb(1.0, 0.0, 0.0)], vec![]);
        assert_eq!(read(same), themed("#ff0000", None));
    }

    #[test]
    fn single_colors_and_appearances_are_read() {
        let single = json!({ "background": { "single": { "_0": solid(rgb(0.2, 0.4, 0.6)) } } });
        assert_eq!(read(single), themed("#336699", None));
        let both = json!({ "background": { "appearanceBased": {
            "dark": solid(rgb(0.0, 0.0, 0.0)), "light": blended(vec![rgb(1.0, 1.0, 0.0), rgb(0.0, 1.0, 1.0)], vec![])
        } } });
        assert_eq!(read(both), themed("#ffff00", Some("#00ffff")));
        let dark_only = json!({ "background": { "appearanceBased": { "light": { "style": 3 }, "dark": solid(rgb(0.0, 0.0, 1.0)) } } });
        assert_eq!(read(dark_only), themed("#0000ff", None));
    }

    #[test]
    fn palettes_and_older_shapes_are_fallbacks() {
        let palette = json!({ "background": { "future": {} }, "primaryColorPalette": {
            "midTone": rgb(0.0, 1.0, 0.0), "shaded": rgb(0.0, 0.0, 0.0)
        } });
        assert_eq!(read(palette), themed("#00ff00", None));
        assert_eq!(read(json!({ "color": rgb(1.0, 0.0, 1.0) })), themed("#ff00ff", None));
        assert_eq!(read(json!({ "gradient": { "baseColors": [rgb(1.0, 0.0, 1.0)] } })), themed("#ff00ff", None));
    }

    #[test]
    fn broken_themes_are_ignored() {
        let broken = [
            json!(null),
            json!([]),
            json!("purple"),
            json!({ "background": { "single": { "_0": blended(vec![], vec![]) } } }),
            json!({ "color": { "red": 1, "green": 0 } }),
            json!({ "color": { "red": "1", "green": 0, "blue": 0 } }),
            json!({ "color": rgb(255.0, 128.0, 0.0) }),
            json!({ "color": rgb(1e300, 0.0, 0.0) }),
        ];
        for window in broken {
            assert_eq!(read(window.clone()), None, "{window}");
        }
        assert_eq!(theme(&json!({ "customInfo": 4 })), None);
        assert_eq!(theme(&json!({})), None);
    }
}
