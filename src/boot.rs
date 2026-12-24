//! Registering a sushi model's connection, and building its database: PHP's `bootSushi`,
//! `configureSushiConnection` and `migrate`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use laravel::config::database::{ConnectionConfig, Source, SqliteJournalMode, SqliteOptions};
use laravel::db::{self, AssertSqlSafe, Connection, DatabaseManager, Values};
use laravel::model::{KeySource, Model, ModelKey};

use crate::provider::{Settings, application};
use crate::schema::{Schema, Type};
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
/// Fails outside a running application, when the model names no connection, when the
/// application or another sushi model already registered that connection, when its rows fail to
/// load, or when the database can't be built. A failed boot registers nothing, so it can be
/// retried.
pub async fn boot<M: crate::Sushi>() -> laravel::Result<Storage> {
    let name = connection_name::<M>()?;
    application()?;
    let manager = db::manager();
    let lock = build_lock(name);
    let _building = lock.lock().await;
    match owner::<M>(&manager, name)? {
        Owner::Booted => storage::<M>(),
        Owner::Free => configure::<M>(&manager, name).await,
    }
}

/// Registers `M`'s connection again and rebuilds its database, even if the application already
/// booted the model: the rows are read again, and a stale cache file is rebuilt.
///
/// This is what PHP's tests do with `resetStatics()` before using the model again.
///
/// # Errors
///
/// Fails as [`boot`] does. Rows that fail to load, or a table that fails to build, keep the
/// previous database.
pub async fn refresh<M: crate::Sushi>() -> laravel::Result<Storage> {
    let name = connection_name::<M>()?;
    application()?;
    let manager = db::manager();
    let lock = build_lock(name);
    let _building = lock.lock().await;
    owner::<M>(&manager, name)?;
    configure::<M>(&manager, name).await
}

/// The lock that boots and refreshes of the connection `name` hold, so that a boot waits for a
/// build in flight instead of finding the connection half-built.
fn build_lock(name: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    Arc::clone(
        LOCKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(name.to_owned())
            .or_default(),
    )
}

/// Who holds the connection a sushi model names.
#[derive(Debug)]
enum Owner {
    /// Nobody registered it yet.
    Free,
    /// Sushi registered it for this model.
    Booted,
}

/// Whether `name` is free, or already holds `M`'s database. A connection the application
/// registered, or another sushi model's, is an error: booting `M` on it would replace it. A
/// connection to `M`'s cache file counts as free once the file is gone, so it's rebuilt.
///
/// The registered database's name tells whose it is: sushi names it after the model's key.
fn owner<M: crate::Sushi>(manager: &DatabaseManager, name: &str) -> laravel::Result<Owner> {
    if !manager.connection_names().iter().any(|known| known == name) {
        return Ok(Owner::Free);
    }
    let settings = Settings::current()?;
    let key = model_key::<M>(name);
    let cache = settings
        .directory
        .join(cache_file_name(&settings.prefix, name, &key));
    let Source::Sqlite(options) = manager.configuration(name)?.source else {
        return Err(registered_by_application::<M>(name));
    };
    let path = options.filename.as_path();
    if is_memory(&options) {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        return if file[MEMORY_PREFIX.len()..].starts_with(&format!("{key}-")) {
            Ok(Owner::Booted)
        } else {
            Err(used_by_another_model::<M>(name))
        };
    }
    if path == cache {
        // A cache file deleted since, by hand or by another build, is rebuilt.
        return Ok(if cache.exists() {
            Owner::Booted
        } else {
            Owner::Free
        });
    }
    let other_cache = path.parent() == Some(settings.directory.as_path())
        && path
            .extension()
            .is_some_and(|extension| extension == "sqlite")
        && path.file_name().is_some_and(|file| {
            file.to_string_lossy()
                .starts_with(&format!("{}-", settings.prefix))
        });
    Err(if other_cache {
        used_by_another_model::<M>(name)
    } else {
        registered_by_application::<M>(name)
    })
}

fn registered_by_application<M: crate::Sushi>(name: &str) -> laravel::Error {
    laravel::Error::msg(format!(
        "the connection `{name}` is already registered by the application; the sushi model `{}` needs a connection of its own",
        M::META.name
    ))
}

fn used_by_another_model<M: crate::Sushi>(name: &str) -> laravel::Error {
    laravel::Error::msg(format!(
        "the connection `{name}` is already used by another sushi model; give `{}` a connection of its own",
        M::META.name
    ))
}

/// The connection of a booted `M`, PHP's `resolveConnection()`.
///
/// # Errors
///
/// Fails outside a running application, when the model names no connection, or when it wasn't
/// booted.
pub fn connection<M: crate::Sushi>() -> laravel::Result<Connection> {
    let name = connection_name::<M>()?;
    application()?;
    db::connection(name)
}

/// Where the database of a booted `M` lives.
///
/// # Errors
///
/// Fails outside a running application, when the model names no connection, or when it wasn't
/// booted.
pub fn storage<M: crate::Sushi>() -> laravel::Result<Storage> {
    let name = connection_name::<M>()?;
    application()?;
    let config = db::manager().configuration(name)?;
    Ok(match config.source {
        Source::Sqlite(options) if !is_memory(&options) => Storage::File(options.filename),
        _ => Storage::Memory,
    })
}

/// The cache file of `M`, PHP's `sushiCachePath()`: `<prefix>-<connection>-<hash>.sqlite` in the
/// cache directory, with the connection's name in kebab case and a hash of its exact name, so two
/// connections whose names differ only in case or punctuation never share a file, and two models
/// on one connection never share one either.
///
/// # Errors
///
/// Fails outside a running application, or when the model names no connection.
pub fn cache_path<M: crate::Sushi>() -> laravel::Result<PathBuf> {
    let settings = Settings::current()?;
    let name = connection_name::<M>()?;
    Ok(settings.directory.join(cache_file_name(
        &settings.prefix,
        name,
        &model_key::<M>(name),
    )))
}

/// The in-memory databases sushi registers are named `sushi-memory-<model key>-<process>-<build>`,
/// with no
/// extension, which tells them apart from cache files and from the application's own
/// `sqlite::memory:` connections.
const MEMORY_PREFIX: &str = "sushi-memory-";

fn is_memory(options: &SqliteOptions) -> bool {
    let path = options.filename.as_path();
    options.in_memory
        && path.extension().is_none()
        && path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(MEMORY_PREFIX))
}

/// The format of the rows sushi stores. Change it whenever the stored form of a row changes: the
/// model's key, and so its cache file's name, changes with it, and a cache built in an earlier
/// format is rebuilt instead of reused. Format 2 stores `Uuid` and `Ulid` values as laravel-rust
/// 0.4 binds them (see `canonical_form`); format 1, of laravel-sushi-rs 0.2, stored them as given.
const CACHE_FORMAT: &str = "2";

/// The hash of the connection's exact name, of the model's path and table, and of
/// [`CACHE_FORMAT`], which names the model's databases. A compiler release that spells the path
/// differently only renames the cache file, which its rebuild invalidates anyway.
fn model_key<M: crate::Sushi>(name: &str) -> String {
    fnv(&[
        name,
        std::any::type_name::<M>(),
        M::META.table,
        CACHE_FORMAT,
    ])
}

/// The FNV-1a hash of `parts`, joined by NUL. It's written here rather than taken from std, whose
/// `DefaultHasher` may change between Rust releases: a rebuild must find the same file.
fn fnv(parts: &[&str]) -> String {
    let hash = parts
        .join("\0")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// `name` in kebab case, with every character a file name can't safely hold replaced, followed by
/// the model's key.
fn cache_file_name(prefix: &str, name: &str, key: &str) -> String {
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
    format!("{prefix}-{}-{key}.sqlite", kebab.trim_end_matches('-'))
}

/// PHP's `configureSushiConnection`: picks one of its three states.
async fn configure<M: crate::Sushi>(
    manager: &DatabaseManager,
    name: &str,
) -> laravel::Result<Storage> {
    if !M::sushi_should_cache() {
        return in_memory::<M>(manager, name).await;
    }

    let Settings { directory, prefix } = Settings::current()?;
    let cache = directory.join(cache_file_name(&prefix, name, &model_key::<M>(name)));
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
        SqliteOptions::new()
            .filename(path)
            .journal_mode(SqliteJournalMode::Delete),
    )
}

/// Builds `M`'s database in memory and registers it as the connection `name`.
///
/// An in-memory database lives as long as its one physical connection, and the framework replaces
/// a connection in cases sushi can't prevent: a query whose future is dropped while the pool pings
/// the idle connection takes it down, and so does [`Connection::disconnect`]. The replacement
/// would be an empty database, so the registered connection fills every physical connection it
/// opens with the table and its rows, from the script [`dump`] writes.
///
/// The database is built once on a connection of its own to write that script. Rows that fail to
/// load or to insert, or a dropped future, register nothing and keep the previous database. After
/// a refresh, a query already running finishes on the old rows, and the next one sees the new ones.
async fn in_memory<M: crate::Sushi>(
    manager: &DatabaseManager,
    name: &str,
) -> laravel::Result<Storage> {
    static DATABASES: AtomicU64 = AtomicU64::new(0);

    // The name tells sushi's databases apart from the application's own `sqlite::memory:`
    // connections; nothing is written there.
    // `SqliteOptions::in_memory` would rename it `:memory:`: set the fields instead.
    let mut options = SqliteOptions::new();
    options.filename = PathBuf::from(format!(
        "{MEMORY_PREFIX}{}-{}-{}",
        model_key::<M>(name),
        std::process::id(),
        DATABASES.fetch_add(1, Ordering::Relaxed)
    ));
    options.in_memory = true;
    // One connection that the pool never closes for its age, so the model's writes stay.
    let mut config = ConnectionConfig::sqlite(options).max_connections(1);
    config.idle_timeout = None;
    config.max_lifetime = None;

    let building = manager.connect(config.clone())?;
    let script = async {
        migrate::<M>(&building).await?;
        dump(&building, M::META.table).await
    }
    .await;
    building.close().await;

    manager.add_connection(name, config.initialize(AssertSqlSafe(script?)));
    Ok(Storage::Memory)
}

/// The SQL that creates `table` as it is in the database of `connection`, with its indexes and its
/// rows. SQLite wrote the definitions and writes the literals, so the copy holds the same values.
async fn dump(connection: &Connection, table: &str) -> laravel::Result<String> {
    let mut script = String::new();
    let definitions = connection
        .query("select sql from sqlite_master where sql is not null and name <> 'sqlite_sequence' order by rowid")
        .select()
        .await?;
    for definition in &definitions {
        script.push_str(&definition.try_get::<String>(0)?);
        script.push_str(";\n");
    }

    // `pragma_table_info` leaves out generated columns, which can't be inserted.
    let columns = connection
        .query("select name from pragma_table_info(?) order by cid")
        .bind(table)
        .select()
        .await?
        .iter()
        .map(|column| Ok(identifier(&column.try_get::<String>(0)?)))
        .collect::<laravel::Result<Vec<_>>>()?;
    // `quote` stops at a NUL character, so a text that holds one is written from its bytes.
    let literals: Vec<String> = columns
        .iter()
        .map(|column| {
            format!(
                "case when typeof({column}) = 'text' and instr({column}, char(0)) > 0 \
                 then 'cast(x''' || hex({column}) || ''' as text)' else quote({column}) end"
            )
        })
        .collect();
    let table = identifier(table);
    let rows = connection
        .query(AssertSqlSafe(format!(
            "select {} from {table} order by rowid",
            literals.join(", ")
        )))
        .select()
        .await?;
    let columns = columns.join(", ");
    for row in &rows {
        let values = (0..row.len())
            .map(|index| row.try_get::<String>(index))
            .collect::<laravel::Result<Vec<_>>>()?;
        script.extend([
            "insert into ",
            &table,
            " (",
            &columns,
            ") values (",
            &values.join(", "),
            ");\n",
        ]);
    }
    Ok(script)
}

/// `name` quoted as an SQLite identifier.
fn identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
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
        Ok::<_, laravel::Error>(())
    }
    .await;
    // A cache that can't be published, like a directory that isn't writable, leaves the model
    // in memory.
    let built = built.map(|()| publish(&building, cache, reference).is_ok());
    if !matches!(built, Ok(true)) {
        let _ = std::fs::remove_file(&building);
    }
    built
}

/// Moves the built file at `building` over `cache`, unless a build that started from a newer
/// reference already published it: a slower build must not replace newer rows with older ones.
/// An exclusive lock on `<cache>.lock` makes the check and the move one step for every process.
fn publish(building: &Path, cache: &Path, reference: Option<SystemTime>) -> std::io::Result<()> {
    let mut lock_path = cache.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock_path = PathBuf::from(lock_path);
    // Another account may own the lock file: a read handle locks it as well.
    let lock = match std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
    {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            std::fs::File::open(&lock_path)?
        }
        opened => opened?,
    };
    lock.lock()?;
    let newer =
        reference.is_some_and(|reference| modified(cache).is_some_and(|cached| cached > reference));
    let published = if newer {
        std::fs::remove_file(building)
    } else {
        std::fs::rename(building, cache)
    };
    lock.unlock()?;
    published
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
fn plan<M: crate::Sushi>(rows: &[Row]) -> (Vec<Column>, Vec<&str>) {
    let schema = M::get_schema();
    let key = M::META.key.name();
    let incrementing = matches!(<M::Key as ModelKey>::source(), KeySource::Database);

    // Keep insertion order independently of the index. A column is inserted
    // even when all its values are null, but a schema-only column is omitted.
    let mut inserted = Vec::new();
    let mut positions = HashMap::new();
    let mut types = Vec::new();
    for row in rows {
        for (index, (name, value)) in row.columns().enumerate() {
            // Rows usually repeat the first row's layout. Only look up the name
            // when a column is new, missing or out of order.
            let position = if inserted.get(index) == Some(&name) {
                index
            } else {
                *positions.entry(name).or_insert_with(|| {
                    inserted.push(name);
                    types.push(None);
                    inserted.len() - 1
                })
            };
            if types[position].is_none() {
                types[position] = value.inferred_type();
            }
        }
    }

    let declared: HashMap<_, _> = schema.columns().collect();
    let mut columns = Vec::new();
    if incrementing && !positions.contains_key(key) && !declared.contains_key(key) {
        columns.push(Column::Increments(key.to_owned()));
    }
    let schema_only = schema
        .columns()
        .map(|(name, _)| name)
        .filter(|name| !positions.contains_key(name));
    for (index, name) in inserted.iter().copied().chain(schema_only).enumerate() {
        let inferred = types.get(index).copied().flatten();
        let declared = declared.get(name).copied();
        if name == key && inferred.or(declared) == Some(Type::Integer) {
            columns.push(Column::Increments(key.to_owned()));
            continue;
        }
        columns.push(Column::Typed(
            name.to_owned(),
            declared.or(inferred).unwrap_or(Type::String),
        ));
    }
    for stamp in [M::META.created_at, M::META.updated_at]
        .into_iter()
        .flatten()
    {
        if !positions.contains_key(stamp.name) && !declared.contains_key(stamp.name) {
            columns.push(Column::Timestamp(stamp.name));
        }
    }
    (columns, inserted)
}

/// Sets a column of a row to the value a row's string parses to, or gives the values back when the
/// string doesn't parse.
type Bind = fn(Values, &str, &str) -> Result<Values, Values>;

/// How `column` of `M` is stored when a row gives it as a string, if the framework binds the
/// column's values in a form of their own: a key that the application generates, as a `Uuid` or a
/// `Ulid` or a `Newtype` over one, and a column `schema` declares [`Type::Uuid`] or [`Type::Ulid`].
/// laravel-rust binds a `Ulid` in lowercase, so a row's `01ARZ3...` is stored as `01arz3...` for
/// `find` and the relations to match it on SQLite, which compares text by case.
fn canonical_form<M: crate::Sushi>(column: &str, schema: &Schema) -> Option<Bind> {
    if column == M::META.key.name()
        && matches!(<M::Key as ModelKey>::source(), KeySource::Generated(_))
    {
        return Some(bind_as::<M::Key>);
    }
    match schema.get(column)? {
        Type::Uuid => Some(bind_as::<laravel::str::Uuid>),
        Type::Ulid => Some(bind_as::<laravel::str::Ulid>),
        _ => None,
    }
}

/// Sets `column` to `text` parsed as a `K`, bound as the framework binds a `K`, or gives `values`
/// back when `text` isn't a `K`: such a value is stored as given, as PHP stores it.
fn bind_as<K: ModelKey>(values: Values, column: &str, text: &str) -> Result<Values, Values> {
    match serde_json::from_value::<K>(serde_json::Value::String(text.to_owned())) {
        Ok(key) => Ok(values.set(column, key)),
        Err(_) => Err(values),
    }
}

/// PHP's `migrate`: creates `M`'s table on `connection` and inserts its rows.
async fn migrate<M: crate::Sushi>(connection: &Connection) -> laravel::Result<()> {
    let rows = M::get_rows().await?;
    let (columns, inserted) = plan::<M>(&rows);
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

    let schema = M::get_schema();
    let canonical: Vec<_> = inserted
        .iter()
        .map(|name| canonical_form::<M>(name, &schema))
        .collect();
    // Every row sets every column it may hold, so the rows of one insert agree.
    for chunk in rows.chunks(M::sushi_insert_chunk_size().max(1)) {
        let values: Vec<Values> = chunk
            .iter()
            .map(|row| {
                let mut cells = row.columns();
                inserted
                    .iter()
                    .zip(&canonical)
                    .fold(Values::new(), |values, (name, canonical)| {
                        let value = match cells.next() {
                            Some((column, value)) if column == *name => value,
                            _ => row.get(name).unwrap_or(&Value::Null),
                        };
                        match (value, canonical) {
                            (Value::String(text), Some(bind)) => bind(values, name, text)
                                .unwrap_or_else(|values| value.set_in(values, name)),
                            _ => value.set_in(values, name),
                        }
                    })
            })
            .collect();
        connection.table(M::META.table).insert(values).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use super::{cache_file_name, publish};

    #[test]
    fn cache_file_names_are_kebab_case() {
        let key = "0123456789abcdef";
        assert_eq!(
            cache_file_name("sushi", "sushi.states", key),
            "sushi-sushi-states-0123456789abcdef.sqlite"
        );
        assert_eq!(
            cache_file_name("sushi", "UserRoles", key),
            "sushi-user-roles-0123456789abcdef.sqlite"
        );
        assert_eq!(
            cache_file_name("app", "a/b\\c", key),
            "app-a-b-c-0123456789abcdef.sqlite"
        );
    }

    fn directory(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("laravel-sushi-rs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn file(path: &Path, contents: &str, modified: SystemTime) {
        std::fs::write(path, contents).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    #[test]
    fn an_older_build_never_replaces_a_newer_cache() {
        let directory = directory("older-build");
        let (cache, building) = (directory.join("cache.sqlite"), directory.join("build.tmp"));
        let older = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let newer = older + Duration::from_secs(60);
        file(&cache, "newer rows", newer);
        file(&building, "older rows", older);

        publish(&building, &cache, Some(older)).unwrap();
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), "newer rows");
        assert!(!building.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_newer_build_replaces_an_older_cache() {
        let directory = directory("newer-build");
        let (cache, building) = (directory.join("cache.sqlite"), directory.join("build.tmp"));
        let older = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let newer = older + Duration::from_secs(60);
        file(&cache, "older rows", older);
        file(&building, "newer rows", newer);

        publish(&building, &cache, Some(newer)).unwrap();
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), "newer rows");
        assert!(!building.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
