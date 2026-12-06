//! Transport backends of the Python language.
//!
//! `httpx2` and `aiohttp` share the plan (`plan.rs`) and the code generator
//! (`codegen.rs`); each one supplies its templates and a
//! [`codegen::Flavor`].

pub mod aiohttp;
mod codegen;
pub mod httpx2;
pub mod plan;
