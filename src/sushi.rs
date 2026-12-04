//! The `Sushi` trait: PHP's `use \Sushi\Sushi;` and the members a model overrides.

use std::future::Future;
use std::path::PathBuf;

use laravel::db::schema::Blueprint;
use laravel::model::Model;

use crate::{Row, Schema};

/// A model whose rows come from an array instead of a database table.
///
/// The model names its own connection with `#[model(connection = "..")]`. Sushi registers that
/// connection on an SQLite database of the model's own, in memory or cached in a file, creates the
/// model's table from the rows, and inserts them. Every query, relation, and pagination method of
/// the model then works as it does on any table.
///
/// Implement [`rows`](Self::rows) for rows written in the code (PHP's `$rows` property), or
/// [`get_rows`](Self::get_rows) for rows read at runtime, from a file or an API.
///
/// ```
/// use laravel::model::model;
/// use laravel_sushi_rs::{Row, Sushi, row};
///
/// #[model(connection = "sushi.states")]
/// pub struct State {
///     pub id: i64,
///     pub abbr: String,
///     pub name: String,
/// }
///
/// impl Sushi for State {
///     fn rows() -> Option<Vec<Row>> {
///         Some(vec![
///             row! { "abbr" => "NY", "name" => "New York" },
///             row! { "abbr" => "CA", "name" => "California" },
///         ])
///     }
/// }
/// ```
pub trait Sushi: Model {
    /// The rows written in the code, PHP's `$rows` property. `None`, the default, means the model
    /// has no such property and reads its rows in [`get_rows`](Self::get_rows).
    ///
    /// Models with these rows are cached between runs by default (see
    /// [`sushi_should_cache`](Self::sushi_should_cache)).
    #[must_use]
    fn rows() -> Option<Vec<Row>> {
        None
    }

    /// The model's rows, PHP's `getRows()`. The default returns [`rows`](Self::rows), or no rows.
    ///
    /// Override it to read the rows at runtime, from a file or an API. Such rows aren't cached
    /// unless [`sushi_should_cache`](Self::sushi_should_cache) says so.
    fn get_rows() -> impl Future<Output = laravel::Result<Vec<Row>>> + Send {
        async { Ok(Self::rows().unwrap_or_default()) }
    }

    /// The column types that win over the ones inferred from the rows, PHP's `$schema` property
    /// and `getSchema()`. A model with no rows needs one for each column besides its key.
    #[must_use]
    fn get_schema() -> Schema {
        Schema::new()
    }

    /// Whether to cache the SQLite database in a file between runs, PHP's `sushiShouldCache()`.
    ///
    /// The default caches models that have [`rows`](Self::rows).
    #[must_use]
    fn sushi_should_cache() -> bool {
        Self::rows().is_some()
    }

    /// The file whose modification time invalidates the cache, PHP's
    /// `sushiCacheReferencePath()`.
    ///
    /// PHP compares the cache with the model's source file. A Rust model's rows are compiled into
    /// the program, so the default compares it with the running executable: a rebuild invalidates
    /// the cache. Return the path of a CSV or JSON file that [`get_rows`](Self::get_rows) reads to
    /// rebuild the cache when that file changes instead.
    #[must_use]
    fn sushi_cache_reference_path() -> Option<PathBuf> {
        std::env::current_exe().ok()
    }

    /// How many rows each insert statement carries, PHP's `$sushiInsertChunkSize`. The default
    /// is 100. Lower it when an insert hits SQLite's limit of bound variables.
    #[must_use]
    fn sushi_insert_chunk_size() -> usize {
        100
    }

    /// Changes the table after sushi defined its columns, before it's created, PHP's
    /// `afterMigrate(Blueprint $table)`, for an index or an extra column with a default.
    fn after_migrate(table: &mut Blueprint) {
        let _ = table;
    }
}
