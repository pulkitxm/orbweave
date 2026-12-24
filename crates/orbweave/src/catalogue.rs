use std::collections::HashMap;

use orbweave_registry::{Group, Registry, RegistryError};

use crate::command::{Command, Handler, TextFormat};
use crate::commands::{browse, data, env, page, surfaces};

pub const PROGRAM: &str = "orbweave";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slice {
    Browse,
    Data,
    Surfaces,
    Page,
    Env,
}

impl Slice {
    pub const ALL: [Slice; 5] = [Slice::Browse, Slice::Data, Slice::Surfaces, Slice::Page, Slice::Env];

    pub const fn name(self) -> &'static str {
        match self {
            Slice::Browse => "browse",
            Slice::Data => "data",
            Slice::Surfaces => "surfaces",
            Slice::Page => "page",
            Slice::Env => "env",
        }
    }

    pub fn groups(self) -> Vec<Group> {
        match self {
            Slice::Browse => browse::groups(),
            Slice::Data => data::groups(),
            Slice::Surfaces => surfaces::groups(),
            Slice::Page => page::groups(),
            Slice::Env => env::groups(),
        }
    }

    pub fn commands(self) -> Vec<Command> {
        match self {
            Slice::Browse => browse::commands(),
            Slice::Data => data::commands(),
            Slice::Surfaces => surfaces::commands(),
            Slice::Page => page::commands(),
            Slice::Env => env::commands(),
        }
    }
}

pub struct Catalogue {
    pub registry: Registry,
    pub handlers: HashMap<&'static str, Handler>,
    pub texts: HashMap<&'static str, TextFormat>,
    pub owners: HashMap<&'static str, Slice>,
}

impl Catalogue {
    pub fn build() -> Result<Catalogue, RegistryError> {
        let mut catalogue =
            Catalogue { registry: Registry::new(PROGRAM), handlers: HashMap::new(), texts: HashMap::new(), owners: HashMap::new() };
        for slice in Slice::ALL {
            for group in slice.groups() {
                catalogue.registry.add_group(group)?;
            }
        }
        for slice in Slice::ALL {
            for command in slice.commands() {
                let id = command.spec.id;
                catalogue.registry.add(command.spec)?;
                catalogue.handlers.insert(id, command.handler);
                if let Some(text) = command.text {
                    catalogue.texts.insert(id, text);
                }
                catalogue.owners.insert(id, slice);
            }
        }
        Ok(catalogue)
    }

    pub fn load() -> Catalogue {
        match Catalogue::build() {
            Ok(catalogue) => catalogue,
            Err(error) => panic!("the command catalogue is inconsistent: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use orbweave_registry::parity;

    use super::*;

    #[test]
    fn the_catalogue_builds_without_duplicates() {
        let catalogue = Catalogue::build().expect("catalogue");
        assert_eq!(catalogue.registry.len(), catalogue.handlers.len());
        assert_eq!(catalogue.registry.len(), catalogue.owners.len());
    }

    #[test]
    fn every_command_passes_the_parity_check() {
        let catalogue = Catalogue::load();
        let problems = parity::check(&catalogue.registry);
        assert!(problems.is_empty(), "{}", problems.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn mcp_names_are_ids_with_underscores() {
        let catalogue = Catalogue::load();
        for spec in catalogue.registry.commands() {
            assert_eq!(spec.tool_name(), spec.id.replace('.', "_"));
        }
    }

    #[test]
    fn cli_words_are_the_id_split_into_words() {
        let catalogue = Catalogue::load();
        for spec in catalogue.registry.commands() {
            let words: Vec<&str> = spec.id.split(['.', '_']).collect();
            assert_eq!(spec.cli, words.as_slice(), "{}", spec.id);
        }
    }
}
