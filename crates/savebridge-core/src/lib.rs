//! SaveBridge engine.
//!
//! Reads a save in one of the supported layouts into a neutral [`model::SaveSet`],
//! and writes a `SaveSet` into another layout. Every layout's rules come from
//! the source code or documentation of the tool that owns it; see
//! `docs/FORMATS.md` for each one, with its sources and how sure we are.

pub mod convert;
pub mod crypto;
pub mod error;
pub mod formats;
pub mod keys;
pub mod locations;
pub mod json;
pub mod model;
pub mod names;
pub mod prefixes;
pub mod profiles;
pub mod progress;
pub mod ps;
pub mod rage;
pub mod sbif;
pub mod util;
pub mod verify;

pub use error::{Code, Note, Result, SbError, Severity};
pub use json::Value;
pub use model::{Blob, BlobData, Platform, SaveSet, Slot, TitleIds};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
