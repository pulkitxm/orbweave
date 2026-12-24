pub mod cli;
pub mod command;
pub mod docs;
pub mod mcp;
pub mod parity;
pub mod registry;
pub mod shape;
pub mod text;
pub mod validate;

#[cfg(test)]
mod sample;

pub use command::{CommandSpec, Effects, Example, Group, Permission, Surfaces};
pub use registry::{Registry, RegistryError, Section};
pub use shape::{Field, JSON_SCHEMA_DIALECT, Shape, object_schema};
pub use validate::{ValidationError, validate, validate_fields};
