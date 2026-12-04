//! Models whose rows come from an array, for [laravel-rust](https://docs.rs/laravel-rust): a port
//! of [`calebporzio/sushi`](https://github.com/calebporzio/sushi), "Eloquent's missing array
//! driver".
//!
//! A sushi model is a regular `#[model]` that names a connection of its own and implements
//! [`Sushi`]. When the application boots it, sushi registers that connection on an SQLite
//! database of the model's own, creates the model's table from the rows, and inserts them. Every
//! query, relation, and pagination method then works on the model as on any table.
//!
//! ```no_run
//! use laravel::model::model;
//! use laravel_sushi_rs::{Row, Sushi, row};
//!
//! #[model(connection = "sushi.states")]
//! pub struct State {
//!     pub id: i64,
//!     pub abbr: String,
//!     pub name: String,
//! }
//!
//! impl Sushi for State {
//!     fn rows() -> Option<Vec<Row>> {
//!         Some(vec![
//!             row! { "abbr" => "NY", "name" => "New York" },
//!             row! { "abbr" => "CA", "name" => "California" },
//!         ])
//!     }
//! }
//!
//! # async fn example() -> laravel::Result<()> {
//! laravel_sushi_rs::boot::<State>().await?; // or `SushiServiceProvider::new().model::<State>()`
//! let new_york = State::query().filter(State::abbr.eq("NY")).first().await?;
//! # Ok(()) }
//! ```
//!
//! See the README for caching, schemas, relations, and what isn't ported.

mod boot;
mod provider;
mod row;
mod schema;
mod sushi;

pub use crate::boot::{Storage, boot, cache_path, connection, connection_name, refresh, storage};
pub use crate::provider::{SushiConfig, SushiServiceProvider};
pub use crate::row::{Row, Value, rows_from_json};
pub use crate::schema::{Schema, Type};
pub use crate::sushi::Sushi;
