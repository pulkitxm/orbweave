use std::collections::BTreeSet;
use std::path::PathBuf;

use orbweave_engine::{OPS, Request};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    version: u32,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    fixture: String,
    runners: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    request: Value,
    #[serde(default)]
    expect: Option<Expectation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expectation {
    #[serde(default)]
    contains: Vec<String>,
    #[serde(default)]
    excludes: Vec<String>,
    #[serde(default)]
    fields: serde_json::Map<String, Value>,
    #[serde(default)]
    error_code: Option<String>,
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn expected() -> Expected {
    let raw = std::fs::read_to_string(dir().join("expected.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn every_case_names_an_existing_fixture_and_runner() {
    let expected = expected();
    assert_eq!(expected.version, 1);
    let mut names = BTreeSet::new();
    for case in &expected.cases {
        assert!(names.insert(case.name.clone()), "duplicate case name {}", case.name);
        assert!(dir().join(&case.fixture).is_file(), "{}: missing fixture {}", case.name, case.fixture);
        assert!(!case.runners.is_empty(), "{}: no runners", case.name);
        for runner in &case.runners {
            assert!(runner == "jsc" || runner == "webview", "{}: unknown runner {runner}", case.name);
        }
        assert!(!case.steps.is_empty(), "{}: no steps", case.name);
    }
}

#[test]
fn every_step_is_a_valid_typed_request() {
    for case in expected().cases {
        for step in case.steps {
            let op = step.request["op"].as_str().unwrap_or_default().to_owned();
            assert!(OPS.contains(&op.as_str()), "{}: unknown op {op}", case.name);
            let rejected_args = step.expect.as_ref().and_then(|expect| expect.error_code.as_deref()) == Some("invalid_args");
            match Request::from_parts(&op, step.request["args"].clone()) {
                Ok(typed) => assert_eq!(typed.op(), op),
                Err(error) => assert!(rejected_args, "{}: {error}", case.name),
            }
            if let Some(expect) = step.expect {
                let checks = expect.contains.len() + expect.excludes.len() + expect.fields.len() + usize::from(expect.error_code.is_some());
                assert!(checks > 0, "{}: empty expectation", case.name);
            }
        }
    }
}

#[test]
fn fixtures_cover_the_required_scenarios() {
    let fixtures: BTreeSet<String> = expected().cases.into_iter().map(|case| case.fixture).collect();
    for name in ["login.html", "controlled.html", "table.html", "iframe.html", "shadow.html", "article.html"] {
        assert!(fixtures.contains(name), "no case uses {name}");
    }
}

#[test]
fn fixtures_have_no_markup_comments() {
    for entry in std::fs::read_dir(dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "html") {
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(!text.contains("<!--"), "{} contains a markup comment", path.display());
        }
    }
}
