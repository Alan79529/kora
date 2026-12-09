//! PKB engine: filesystem vault, SQLite memory, and knowledge search.

pub mod db;
pub mod engine;
pub mod error;
pub mod glossary;
pub mod index;
pub mod knowledge;
pub mod memory;
pub mod paths;

pub use engine::Engine;
pub use error::Error;
pub use glossary::DomainGlossary;
pub use memory::Store;
pub use paths::Paths;
