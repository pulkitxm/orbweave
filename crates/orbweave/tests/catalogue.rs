use std::collections::HashMap;

use orbweave::catalogue::{Catalogue, Slice};
use orbweave::server::profiles;

const APP_DOC: &str = include_str!("../../../docs/app.md");

struct Row {
    slice: String,
    id: String,
    permission: String,
    cli: String,
    tool: String,
    profile: String,
}

fn unquote(cell: &str) -> String {
    cell.trim().trim_matches('`').to_owned()
}

fn rows() -> (Vec<Row>, HashMap<String, usize>) {
    let mut rows = Vec::new();
    let mut declared = HashMap::new();
    let mut slice = None;
    let mut in_catalogue = false;
    for line in APP_DOC.lines() {
        if line.starts_with("## ") {
            in_catalogue = line == "## Command catalogue";
            continue;
        }
        if !in_catalogue {
            continue;
        }
        if let Some(rest) = line.strip_prefix("### ") {
            let mut parts = rest.split(" (");
            let name = parts.next().unwrap_or_default().to_owned();
            let count = parts.next().and_then(|c| c.split_whitespace().next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            declared.insert(name.clone(), count);
            slice = Some(name);
            continue;
        }
        let Some(slice) = &slice else { continue };
        if !line.starts_with("| `") {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').collect();
        assert!(cells.len() >= 5, "malformed catalogue row: {line}");
        rows.push(Row {
            slice: slice.clone(),
            id: unquote(cells[0]),
            permission: cells[1].trim().to_owned(),
            cli: unquote(cells[2]),
            tool: unquote(cells[3]),
            profile: cells[4].trim().to_owned(),
        });
    }
    (rows, declared)
}

#[test]
fn the_catalogue_tables_follow_the_naming_rules() {
    let (rows, declared) = rows();
    assert!(!rows.is_empty());
    for row in &rows {
        assert_eq!(row.tool, row.id.replace('.', "_"), "{}: the MCP name is the id with underscores", row.id);
        assert_eq!(row.cli, format!("orbweave {}", row.id.replace('.', " ")), "{}: the CLI path is the id split into words", row.id);
        assert!(Slice::ALL.iter().any(|slice| slice.name() == row.slice), "unknown slice {}", row.slice);
        assert!(["Read", "Interact", "Navigate", "Manage", "Sensitive", "Admin"].contains(&row.permission.as_str()), "{}", row.id);
        let core = profiles::CORE.contains(&row.tool.as_str());
        assert_eq!(core, row.profile == "core", "{}: profile {}", row.id, row.profile);
        if !core && row.profile != "full" {
            assert!(profiles::enabled("core", std::slice::from_ref(&row.profile), &row.tool), "{} is not in pack {}", row.id, row.profile);
        }
    }
    for (slice, count) in declared {
        assert_eq!(rows.iter().filter(|row| row.slice == slice).count(), count, "the {slice} heading count is wrong");
    }
    let mut seen = std::collections::HashSet::new();
    for row in &rows {
        assert!(seen.insert(&row.id), "{} is listed twice", row.id);
    }
    assert_eq!(rows.iter().filter(|row| row.profile == "core").count(), profiles::CORE.len());
}

#[test]
fn every_registered_command_is_documented_under_its_owner() {
    let (rows, _) = rows();
    let catalogue = Catalogue::load();
    for spec in catalogue.registry.commands() {
        let Some(row) = rows.iter().find(|row| row.id == spec.id) else {
            panic!("{} is registered but missing from docs/app.md", spec.id);
        };
        let owner = catalogue.owners[spec.id];
        assert_eq!(row.slice, owner.name(), "{} is documented under {} but registered by {}", spec.id, row.slice, owner.name());
        assert_eq!(row.permission.to_lowercase(), spec.permission.as_str().to_lowercase(), "{}: permission", spec.id);
        assert_eq!(spec.tool_name(), row.tool);
    }
}
