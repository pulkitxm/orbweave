use std::collections::BTreeMap;
use std::fmt;

use crate::command::{CommandSpec, Group};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    DuplicateCommand(&'static str),
    DuplicateGroup(&'static str),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::DuplicateCommand(id) => write!(f, "command {id} is already registered"),
            RegistryError::DuplicateGroup(name) => write!(f, "group {name} is already registered"),
        }
    }
}

impl std::error::Error for RegistryError {}

#[derive(Debug, Clone, PartialEq)]
pub struct Registry {
    program: &'static str,
    groups: Vec<Group>,
    commands: BTreeMap<&'static str, CommandSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section<'a> {
    pub name: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
    pub commands: Vec<&'a CommandSpec>,
}

impl Registry {
    pub fn new(program: &'static str) -> Self {
        Registry { program, groups: Vec::new(), commands: BTreeMap::new() }
    }

    pub fn program(&self) -> &'static str {
        self.program
    }

    pub fn add_group(&mut self, group: Group) -> Result<(), RegistryError> {
        if self.group(group.name).is_some() {
            return Err(RegistryError::DuplicateGroup(group.name));
        }
        self.groups.push(group);
        Ok(())
    }

    pub fn add(&mut self, spec: CommandSpec) -> Result<(), RegistryError> {
        if self.commands.contains_key(spec.id) {
            return Err(RegistryError::DuplicateCommand(spec.id));
        }
        self.commands.insert(spec.id, spec);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&CommandSpec> {
        self.commands.get(id)
    }

    pub fn commands(&self) -> impl Iterator<Item = &CommandSpec> {
        self.commands.values()
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.name == name)
    }

    pub fn in_group<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CommandSpec> + 'a {
        self.commands().filter(move |spec| spec.group == name)
    }

    pub fn by_tool_name(&self, name: &str) -> Option<&CommandSpec> {
        self.commands().find(|spec| spec.surfaces.mcp && spec.tool_name() == name)
    }

    pub fn by_cli_path<S: AsRef<str>>(&self, words: &[S]) -> Option<&CommandSpec> {
        self.cli_commands().filter(|spec| starts_with(words, spec.cli)).max_by_key(|spec| spec.cli.len())
    }

    pub fn cli_commands(&self) -> impl Iterator<Item = &CommandSpec> {
        self.commands().filter(|spec| spec.surfaces.cli && !spec.cli.is_empty())
    }

    pub fn under_cli_prefix<'a, S: AsRef<str>>(&'a self, prefix: &'a [S]) -> impl Iterator<Item = &'a CommandSpec> + 'a {
        self.cli_commands().filter(move |spec| spec.cli.len() > prefix.len() && starts_with(spec.cli, prefix))
    }

    pub fn sections(&self) -> Vec<Section<'_>> {
        let mut sections: Vec<Section<'_>> = self
            .groups
            .iter()
            .map(|group| Section {
                name: group.name,
                title: group.title,
                summary: group.summary,
                commands: self.in_group(group.name).collect(),
            })
            .collect();
        for spec in self.commands() {
            if self.group(spec.group).is_some() {
                continue;
            }
            match sections.iter_mut().find(|section| section.name == spec.group) {
                Some(section) => section.commands.push(spec),
                None => sections.push(Section { name: spec.group, title: spec.group, summary: "", commands: vec![spec] }),
            }
        }
        sections.retain(|section| !section.commands.is_empty());
        sections
    }
}

fn starts_with<A: AsRef<str>, B: AsRef<str>>(words: &[A], prefix: &[B]) -> bool {
    words.len() >= prefix.len() && words.iter().zip(prefix).all(|(word, part)| word.as_ref() == part.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample;

    #[test]
    fn commands_iterate_in_id_order() {
        let registry = sample();
        let ids: Vec<&str> = registry.commands().map(|spec| spec.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted);
        assert_eq!(registry.len(), ids.len());
        assert!(!registry.is_empty());
    }

    #[test]
    fn duplicates_are_rejected() {
        let mut registry = sample();
        let spec = registry.get("tab.open").unwrap().clone();
        assert_eq!(registry.add(spec), Err(RegistryError::DuplicateCommand("tab.open")));
        let group = registry.groups()[0];
        assert_eq!(registry.add_group(group), Err(RegistryError::DuplicateGroup(group.name)));
        assert_eq!(RegistryError::DuplicateCommand("x.y").to_string(), "command x.y is already registered");
    }

    #[test]
    fn lookups_by_tool_name_and_cli_path() {
        let registry = sample();
        assert_eq!(registry.by_tool_name("page_snapshot").map(|s| s.id), Some("page.snapshot"));
        assert!(registry.by_tool_name("page.snapshot").is_none());
        let words = ["tab", "open", "https://example.com"];
        assert_eq!(registry.by_cli_path(&words).map(|s| s.id), Some("tab.open"));
        assert!(registry.by_cli_path(&["tab"]).is_none());
        assert!(registry.by_cli_path::<&str>(&[]).is_none());
    }

    #[test]
    fn prefix_lists_commands_below_a_path() {
        let registry = sample();
        let ids: Vec<&str> = registry.under_cli_prefix(&["tab"]).map(|s| s.id).collect();
        assert!(ids.contains(&"tab.open"));
        assert!(ids.iter().all(|id| id.starts_with("tab.")));
    }

    #[test]
    fn sections_follow_group_registration_order() {
        let registry = sample();
        let names: Vec<&str> = registry.sections().iter().map(|s| s.name).collect();
        let registered: Vec<&str> = registry.groups().iter().map(|g| g.name).collect();
        assert_eq!(names, registered);
        let total: usize = registry.sections().iter().map(|s| s.commands.len()).sum();
        assert_eq!(total, registry.len());
    }

    #[test]
    fn sections_include_unregistered_groups_last() {
        let mut registry = sample();
        let mut spec = registry.get("tab.list").unwrap().clone();
        spec.id = "zone.list";
        spec.group = "zone";
        spec.cli = &["zone", "list"];
        registry.add(spec).unwrap();
        let sections = registry.sections();
        let last = sections.last().unwrap();
        assert_eq!(last.name, "zone");
        assert_eq!(last.title, "zone");
    }
}
