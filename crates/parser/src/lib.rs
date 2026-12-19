//! Bangla phonetic engine (Avro algorithm, ported to Rust).
//!
//! This crate is a derivative of the MPL-2.0 Avro-Keyboard phonetic
//! state machine and is therefore licensed MPL-2.0. See LICENSE.md.
//!
//! Pure Rust: no Win32 dependencies, unit-testable anywhere.

pub mod autocorrect;
pub mod bangla;
pub mod candidate_dict;
pub mod database;
pub mod engine;
pub mod lm;
pub mod parser;
pub mod phonetic_search;
pub mod regexbuilder;
mod rvals_generated;
pub mod settings_defaults;

pub use autocorrect::Autocorrect;
pub use database::WordDb;
pub use engine::{search_candidates, Engine, EngineOptions, PhoneticMode};
pub use lm::{FstLm, LanguageModel, NoLm};
pub use parser::PhoneticParser;
