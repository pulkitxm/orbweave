use serde_json::{Value, json};

pub fn between(before: &Value, after: &Value) -> Vec<Value> {
    let mut changes = Vec::new();
    compare(&mut Vec::new(), before, after, &mut changes);
    changes
}

pub fn at(mut path: Vec<Value>, before: Option<&Value>, after: &Value) -> Vec<Value> {
    let Some(before) = before else {
        return vec![json!({ "at": path, "value": after })];
    };
    let mut changes = Vec::new();
    compare(&mut path, before, after, &mut changes);
    changes
}

fn compare(path: &mut Vec<Value>, before: &Value, after: &Value, changes: &mut Vec<Value>) {
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            for key in old.keys().filter(|key| !new.contains_key(*key)) {
                path.push(json!(key));
                changes.push(json!({ "at": path }));
                path.pop();
            }
            for (key, value) in new {
                path.push(json!(key));
                match old.get(key) {
                    Some(known) => compare(path, known, value, changes),
                    None => changes.push(json!({ "at": path, "value": value })),
                }
                path.pop();
            }
        }
        (Value::Array(old), Value::Array(new)) => compare_lists(path, old, new, changes),
        _ if before == after => {}
        _ => changes.push(json!({ "at": path, "value": after })),
    }
}

fn compare_lists(path: &mut Vec<Value>, old: &[Value], new: &[Value], changes: &mut Vec<Value>) {
    let start = old.iter().zip(new).take_while(|(a, b)| same_item(a, b)).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| same_item(a, b)).count();
    let (old_end, new_end) = (old.len() - end, new.len() - end);
    if start < old_end || start < new_end {
        changes.push(json!({ "at": path, "from": start, "cut": old_end - start, "put": new[start..new_end] }));
    }
    let head = old[..start].iter().zip(&new[..start]).enumerate();
    let tail = old[old_end..].iter().zip(&new[new_end..]).enumerate().map(|(at, pair)| (new_end + at, pair));
    for (at, (known, value)) in head.chain(tail) {
        path.push(json!(at));
        compare(path, known, value, changes);
        path.pop();
    }
}

fn same_item(a: &Value, b: &Value) -> bool {
    match (a.get("id"), b.get("id")) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: usize) -> Value {
        json!({ "id": format!("t{id}"), "title": format!("Tab {id}") })
    }

    fn state(ids: impl Iterator<Item = usize>, active: &str) -> Value {
        json!({ "active": active, "spaces": [{ "id": "s", "today": ids.map(tab).collect::<Vec<_>>() }] })
    }

    #[test]
    fn equal_states_need_no_message() {
        assert!(between(&state(0..300, "t0"), &state(0..300, "t0")).is_empty());
    }

    #[test]
    fn opening_switching_and_closing_send_the_change_and_not_the_tabs() {
        let before = state(1..301, "t1");
        assert_eq!(
            between(&before, &state(0..301, "t0")),
            [json!({ "at": ["active"], "value": "t0" }), json!({ "at": ["spaces", 0, "today"], "from": 0, "cut": 0, "put": [tab(0)] })]
        );
        assert_eq!(between(&before, &state(1..301, "t9")), [json!({ "at": ["active"], "value": "t9" })]);
        assert_eq!(
            between(&before, &state((1..301).filter(|id| *id != 150), "t1")),
            [json!({ "at": ["spaces", 0, "today"], "from": 149, "cut": 1, "put": [] })]
        );
    }

    #[test]
    fn a_new_title_after_an_opened_tab_is_found_at_its_new_place() {
        let mut after = state(0..4, "t1");
        after["spaces"][0]["today"][3]["title"] = json!("Loaded");
        assert_eq!(
            between(&state(1..4, "t1"), &after),
            [
                json!({ "at": ["spaces", 0, "today"], "from": 0, "cut": 0, "put": [tab(0)] }),
                json!({ "at": ["spaces", 0, "today", 3, "title"], "value": "Loaded" }),
            ]
        );
    }

    #[test]
    fn keys_come_and_go_and_kinds_can_change() {
        assert_eq!(
            between(&json!({ "a": 1, "b": [1], "c": { "d": 1 } }), &json!({ "b": null, "c": { "e": 2 } })),
            [
                json!({ "at": ["a"] }),
                json!({ "at": ["b"], "value": null }),
                json!({ "at": ["c", "d"] }),
                json!({ "at": ["c", "e"], "value": 2 }),
            ]
        );
    }
}
