//! Registering a sushi model's connection, and building its database: PHP's `bootSushi`,
//! `configureSushiConnection` and `migrate`.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use laravel::config::database::{ConnectionConfig, Source};
use laravel::db::sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use laravel::db::{self, AnyConnection, DatabaseManager, Values};
use laravel::model::{KeySource, Model, ModelKey};

use crate::provider::Settings;
use crate::schema::Type;
use crate::{Row, Value};

/// Where a sushi model's database lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Storage {
    /// An in-memory database, rebuilt every time the application boots.
    Memory,
    /// A cache file, reused while it's newer than the model's reference path.
    File(PathBuf),
}

/// The name of the connection that `M` declares with `#[model(connection = "..")]`.
///
/// # Errors
///
/// Fails when the model doesn't name a connection: a sushi model needs one of its own.
pub fn connection_name<M: Model>() -> laravel::Result<&'static str> {
    M::META.connection.ok_or_else(|| {
        laravel::Error::msg(format!(
            "the sushi model `{}` must name its own connection with `#[model(connection = \"..\")]`",
            M::META.name
        ))
    })
}

/// Registers `M`'s connection and builds its database, unless the application already did.
///
/// This is PHP's `bootSushi`. The [`SushiServiceProvider`](crate::SushiServiceProvider) calls it
/// for every model it lists when the application boots. Call it yourself to boot a model on
/// first use instead.
///
/// # Errors
///
/// Fails when the model names no connection, when its rows fail to load, or when the database
/// can't be built.
pub async fn boot<M: crate::Sushi>() -> laravel::Result<Storage> {
    let name = connection_name::<M>()?;
    let manager = db::manager();
    if manager.connection_names().iter().any(|known| known == name) {
        return storage::<M>();
    }
    configure::<M>(&manager, name).await
}

/// Registers `M`'s connection again and rebuilds its database, even if the application already
/// booted the model: the rows are read again, and a stale cache file is rebuilt.
///
/// This is what PHP's tests do with `resetStatics()` before using the model again.
///
/// # Errors
///
/// Fails as [`boot`] does.
pub async fn refresh<M: crate::Sushi>() -> laravel::Result<Storage> {
    let name = connection_name::<M>()?;
    configure::<M>(&db::manager(), name).await
}

/// The connection of a booted `M`, PHP's `resolveConnection()`.
///
/// # Errors
///
/// Fails when the model names no connection, or wasn't booted.
pub fn connection<M: crate::Sushi>() -> laravel::Result<AnyConnection> {
    db::connection(connection_name::<M>()?)
}

/// Where the database of a booted `M` lives.
///
/// # Errors
///
/// Fails when the model names no connection, or wasn't booted.
pub fn storage<M: crate::Sushi>() -> laravel::Result<Storage> {
    let config = db::manager().configuration(connection_name::<M>()?)?;
    Ok(match config.source {
        Source::Sqlite(options) if !is_memory(&options) => {
            Storage::File(options.get_filename().to_path_buf())
        }
        _ => Storage::Memory,
    })
}

/// The cache file of `M`, PHP's `sushiCachePath()`: `<prefix>-<connection>.sqlite` in the cache
/// directory, with the connection's name in kebab case.
///
/// # Errors
///
/// Fails when the model names no connection.
pub fn cache_path<M: crate::Sushi>() -> laravel::Result<PathBuf> {
    let settings = Settings::current();
    Ok(settings
        .directory
        .join(cache_file_name(&settings.prefix, connection_name::<M>()?)))
}

fn is_memory(options: &SqliteConnectOptions) -> bool {
    let filename = options.get_filename().to_string_lossy();
    filename == ":memory:" || filename.starts_with("file:sqlx-in-memory")
}

/// `name` in kebab case, with every character a file name can't safely hold replaced.
fn cache_file_name(prefix: &str, name: &str) -> String {
    let mut kebab = String::new();
    let mut previous_lower = false;
    for character in name.chars() {
        if character.is_ascii_uppercase() {
            if previous_lower {
                kebab.push('-');
            }
            kebab.push(character.to_ascii_lowercase());
            previous_lower = false;
        } else if character.is_ascii_alphanumeric() {
            kebab.push(character);
            previous_lower = true;
        } else {
            if !kebab.ends_with('-') && !kebab.is_empty() {
                kebab.push('-');
            }
            previous_lower = false;
        }
    }
    format!("{prefix}-{}.sqlite", kebab.trim_end_matches('-'))
}

/// PHP's `configureSushiConnection`: picks one of its three states.
async fn configure<M: crate::Sushi>(
    manager: &DatabaseManager,
    name: &str,
) -> laravel::Result<Storage> {
    if !M::sushi_should_cache() {
        return in_memory::<M>(manager, name).await;
    }

    let Settings { directory, prefix } = Settings::current();
    let cache = directory.join(cache_file_name(&prefix, name));
    let reference = M::sushi_cache_reference_path().and_then(|path| modified(&path));

    // 'cache-file-found-and-up-to-date'. Like PHP's `filemtime`, a missing reference never makes
    // the cache stale.
    if let Some(cached) = modified(&cache)
        && reference.is_none_or(|reference| reference <= cached)
    {
        manager.add_connection(name, file_config(&cache));
        return Ok(Storage::File(cache));
    }

    // 'cache-file-not-found-or-stale', when the directory exists and is writable.
    if directory.is_dir() && build_cache::<M>(manager, &cache, reference).await? {
        manager.add_connection(name, file_config(&cache));
        return Ok(Storage::File(cache));
    }

    // 'no-caching-capabilities'.
    in_memory::<M>(manager, name).await
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

fn file_config(path: &Path) -> ConnectionConfig {
    ConnectionConfig::sqlite(
        SqliteConnectOptions::new()
            .filename(path)
            .journal_mode(SqliteJournalMode::Delete),
    )
}

/// Registers an in-memory database for `name` and builds it there. Its one connection must stay
/// open, so the pool never closes it.
async fn in_memory<M: crate::Sushi>(
    manager: &DatabaseManager,
    name: &str,
) -> laravel::Result<Storage> {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
    let mut config = ConnectionConfig::sqlite(options).max_connections(1);
    config.idle_timeout = None;
    config.max_lifetime = None;
    manager.add_connection(name, config);
    migrate::<M>(&manager.connection(name)?).await?;
    Ok(Storage::Memory)
}

/// Builds the cache file at `cache`. Returns `false` when the directory isn't writable.
///
/// PHP truncates the cache file and builds it in place, and ignores the "table already exists"
/// error of a concurrent build. This port builds a file of its own next to it and moves it over
/// the cache once it's complete, so a concurrent request never reads a half-built database.
async fn build_cache<M: crate::Sushi>(
    manager: &DatabaseManager,
    cache: &Path,
    reference: Option<SystemTime>,
) -> laravel::Result<bool> {
    static BUILDS: AtomicU64 = AtomicU64::new(0);
    let mut building = cache.as_os_str().to_owned();
    building.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        BUILDS.fetch_add(1, Ordering::Relaxed)
    ));
    let building = PathBuf::from(building);
    if std::fs::File::create_new(&building).is_err() {
        return Ok(false);
    }

    let built = async {
        let connection = manager.connect(file_config(&building).max_connections(1))?;
        let migrated = migrate::<M>(&connection).await;
        connection.close().await;
        migrated?;
        if let Some(reference) = reference {
            // PHP's `touch($cachePath, filemtime($dataPath))`.
            std::fs::File::options()
                .write(true)
                .open(&building)?
                .set_modified(reference)?;
        }
        std::fs::rename(&building, cache)?;
        Ok::<_, laravel::Error>(())
    }
    .await;
    if built.is_err() {
        let _ = std::fs::remove_file(&building);
    }
    built.map(|()| true)
}

/// How sushi creates one column of the table.
#[derive(Debug)]
enum Column {
    /// The auto-incrementing key.
    Increments(String),
    /// A nullable column of a type.
    Typed(String, Type),
    /// A nullable timestamp column that the model sets itself.
    Timestamp(&'static str),
}

/// PHP's `createTable` and `createTableWithNoData`: the columns of `M`'s table, from its rows and
/// its schema.
fn plan<M: crate::Sushi>(rows: &[Row]) -> Vec<Column> {
    let schema = M::get_schema();
    let key = M::META.key.name();
    let incrementing = matches!(<M::Key as ModelKey>::source(), KeySource::Database);

    // Every column of the rows, in the order they first appear, then the schema's others.
    let mut names: Vec<&str> = Vec::new();
    for row in rows {
        for (name, _) in row.columns() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    for (name, _) in schema.columns() {
        if !names.contains(&name) {
            names.push(name);
        }
    }

    let mut columns = Vec::new();
    if incrementing && !names.contains(&key) {
        columns.push(Column::Increments(key.to_owned()));
    }
    for name in &names {
        // The first value that isn't null decides the type.
        let inferred = rows
            .iter()
            .filter_map(|row| row.get(name))
            .find_map(Value::inferred_type);
        let declared = schema.get(name);
        if *name == key && inferred.or(declared) == Some(Type::Integer) {
            columns.push(Column::Increments(key.to_owned()));
            continue;
        }
        columns.push(Column::Typed(
            (*name).to_owned(),
            declared.or(inferred).unwrap_or(Type::String),
        ));
    }
    for stamp in [M::META.created_at, M::META.updated_at]
        .into_iter()
        .flatten()
    {
        if !names.contains(&stamp.name) {
            columns.push(Column::Timestamp(stamp.name));
        }
    }
    columns
}

/// PHP's `migrate`: creates `M`'s table on `connection` and inserts its rows.
async fn migrate<M: crate::Sushi>(connection: &AnyConnection) -> laravel::Result<()> {
    let rows = M::get_rows().await?;
    let columns = plan::<M>(&rows);
    connection
        .schema()
        .create(M::META.table, |table| {
            for column in &columns {
                match column {
                    Column::Increments(name) => {
                        table.increments(name.as_str());
                    }
                    Column::Typed(name, kind) => {
                        kind.add(table, name).nullable();
                    }
                    Column::Timestamp(name) => {
                        table.timestamp(*name).nullable();
                    }
                }
            }
            M::after_migrate(table);
        })
        .await?;

    // Every row sets every column it may hold, so the rows of one insert agree.
    let inserted: Vec<&str> = columns
        .iter()
        .filter_map(|column| match column {
            Column::Increments(name) | Column::Typed(name, _) => Some(name.as_str()),
            Column::Timestamp(_) => None,
        })
        .filter(|name| rows.iter().any(|row| row.has(name)))
        .collect();
    for chunk in rows.chunks(M::sushi_insert_chunk_size().max(1)) {
        let values: Vec<Values> = chunk
            .iter()
            .map(|row| {
                inserted.iter().fold(Values::new(), |values, name| {
                    row.get(name).unwrap_or(&Value::Null).set_in(values, name)
                })
            })
            .collect();
        connection.table(M::META.table).insert(values).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::cache_file_name;

    #[test]
    fn cache_file_names_are_kebab_case() {
        assert_eq!(
            cache_file_name("sushi", "sushi.states"),
            "sushi-sushi-states.sqlite"
        );
        assert_eq!(
            cache_file_name("sushi", "UserRoles"),
            "sushi-user-roles.sqlite"
        );
        assert_eq!(cache_file_name("app", "a/b\\c"), "app-a-b-c.sqlite");
    }
}
