//! Caching a sushi model's database in a file: `sushiShouldCache`, `sushiCacheReferencePath` and
//! the three states of PHP's `configureSushiConnection`.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::*;
use laravel::Application;
use laravel::db;
use laravel::model::model;
use laravel_sushi_rs::{Row, Storage, Sushi, SushiServiceProvider, rows_from_json};

/// A model whose rows come from a JSON file, cached until the file changes: the README's CSV
/// example. Only `rows_are_rebuilt_when_the_reference_file_changes` uses it.
#[model(connection = "sushi.file_roles")]
pub struct FileRole {
    pub id: i64,
    pub label: String,
}

fn roles_file() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("roles-{}.json", std::process::id()))
}

impl Sushi for FileRole {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        let json = std::fs::read_to_string(roles_file())?;
        rows_from_json(serde_json::from_str(&json)?)
    }

    fn sushi_should_cache() -> bool {
        true
    }

    fn sushi_cache_reference_path() -> Option<PathBuf> {
        Some(roles_file())
    }
}

fn record_queries() -> Arc<Mutex<Vec<String>>> {
    let queries = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&queries);
    db::listen(move |query| recorded.lock().unwrap().push(query.sql.clone()));
    queries
}

fn created_tables(queries: &Arc<Mutex<Vec<String>>>) -> usize {
    std::mem::take(&mut *queries.lock().unwrap())
        .iter()
        .filter(|sql| sql.starts_with("create table"))
        .count()
}

fn cached_file(storage: Storage) -> PathBuf {
    match storage {
        Storage::File(path) => path,
        Storage::Memory => panic!("the model isn't cached"),
    }
}

#[laravel::test(app = sqlite)]
async fn caches_the_sqlite_file_when_the_cache_directory_is_available() -> laravel::Result<()> {
    assert_eq!(Foo::query().count().await?, 3);
    let file = cached_file(laravel_sushi_rs::storage::<Foo>()?);
    assert!(file.is_file());
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("sushi-sushi-foos-"), "{name}");
    assert_eq!(file, laravel_sushi_rs::cache_path::<Foo>()?);

    // The cache file takes the modification time of the reference, the running executable.
    let reference = std::env::current_exe()?.metadata()?.modified()?;
    assert_eq!(file.metadata()?.modified()?, reference);

    // No building file is left behind.
    let leftovers = std::fs::read_dir(file.parent().unwrap())?
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        })
        .count();
    assert_eq!(leftovers, 0);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn an_up_to_date_cache_file_is_reused() -> laravel::Result<()> {
    let queries = record_queries();
    let storage = laravel_sushi_rs::refresh::<Foo>().await?;
    assert_eq!(created_tables(&queries), 0);
    assert_eq!(storage, laravel_sushi_rs::storage::<Foo>()?);
    assert_eq!(Foo::query().count().await?, 3);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn a_stale_cache_file_is_rebuilt() -> laravel::Result<()> {
    let file = cached_file(laravel_sushi_rs::storage::<Foo>()?);
    // A cache file older than the executable, as after a rebuild of the program.
    std::fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_hours(24))?;

    let queries = record_queries();
    laravel_sushi_rs::refresh::<Foo>().await?;
    assert_eq!(created_tables(&queries), 1);
    assert_eq!(
        file.metadata()?.modified()?,
        std::env::current_exe()?.metadata()?.modified()?
    );
    assert_eq!(Foo::query().count().await?, 3);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn rows_are_rebuilt_when_the_reference_file_changes() -> laravel::Result<()> {
    let file = roles_file();
    std::fs::write(
        &file,
        r#"[{"id": 1, "label": "admin"}, {"id": 2, "label": "user"}]"#,
    )?;
    let storage = laravel_sushi_rs::boot::<FileRole>().await?;
    assert!(matches!(storage, Storage::File(_)));
    assert_eq!(FileRole::query().count().await?, 2);

    // Booting again while the file hasn't changed reuses the cache, even if the rows would differ.
    std::fs::write(&file, r#"[{"id": 1, "label": "admin"}]"#)?;
    let unchanged = SystemTime::now() - Duration::from_hours(1);
    std::fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(unchanged)?;
    let queries = record_queries();
    laravel_sushi_rs::refresh::<FileRole>().await?;
    assert_eq!(created_tables(&queries), 0);
    assert_eq!(FileRole::query().count().await?, 2);

    // A newer file rebuilds the cache with the file's rows.
    std::fs::write(
        &file,
        r#"[{"id": 1, "label": "admin"}, {"id": 2, "label": "user"}, {"id": 3, "label": "guest"}]"#,
    )?;
    laravel_sushi_rs::refresh::<FileRole>().await?;
    assert_eq!(created_tables(&queries), 1);
    let labels: Vec<String> = FileRole::query()
        .order_by(FileRole::id)
        .pluck(FileRole::label)
        .await?;
    assert_eq!(labels, ["admin", "user", "guest"]);
    std::fs::remove_file(file)?;
    Ok(())
}

fn with_cache_path(path: &std::path::Path) -> Application {
    configure("sqlite::memory:")
        .with_env("SUSHI_CACHE_PATH", path.to_string_lossy().as_ref())
        .create()
}

fn missing_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sushi-non-existent-path")
}

fn without_cache_directory() -> Application {
    with_cache_path(&missing_directory())
}

#[laravel::test(app = without_cache_directory)]
async fn uses_memory_when_the_cache_directory_is_not_found() -> laravel::Result<()> {
    assert_eq!(Foo::query().count().await?, 3);
    assert!(!missing_directory().exists());
    assert_eq!(laravel_sushi_rs::storage::<Foo>()?, Storage::Memory);
    Ok(())
}

fn read_only_directory() -> PathBuf {
    let directory = cache_directory();
    let mut permissions = directory.metadata().unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&directory, permissions).unwrap();
    directory
}

fn with_read_only_cache_directory() -> Application {
    with_cache_path(&read_only_directory())
}

#[laravel::test(app = with_read_only_cache_directory)]
async fn uses_memory_when_the_cache_directory_is_not_writable() -> laravel::Result<()> {
    assert_eq!(Foo::query().count().await?, 3);
    assert_eq!(laravel_sushi_rs::storage::<Foo>()?, Storage::Memory);
    let directory = laravel_sushi_rs::cache_path::<Foo>()?
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(std::fs::read_dir(&directory)?.count(), 0);
    let mut permissions = directory.metadata()?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&directory, permissions)?;
    Ok(())
}

fn with_cache_prefix() -> Application {
    configure("sqlite::memory:")
        .with_env("SUSHI_CACHE_PREFIX", "fixtures")
        .create()
}

#[laravel::test(app = with_cache_prefix)]
async fn the_cache_prefix_names_the_files() -> laravel::Result<()> {
    let file = cached_file(laravel_sushi_rs::storage::<Foo>()?);
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("fixtures-sushi-foos-"), "{name}");
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn rows_read_at_runtime_are_not_cached_by_default() -> laravel::Result<()> {
    // `VaryingType` and `Currency` implement `get_rows` and not `rows`.
    assert_eq!(laravel_sushi_rs::storage::<VaryingType>()?, Storage::Memory);
    assert_eq!(laravel_sushi_rs::storage::<Currency>()?, Storage::Memory);
    assert!(
        !laravel_sushi_rs::cache_path::<VaryingType>()?.exists(),
        "an uncached model wrote its cache file"
    );
    Ok(())
}

/// An application that doesn't register the provider, and boots its models itself.
fn without_provider() -> Application {
    Application::configure()
        .for_testing(common::cache_directory())
        .with_env("DB_CONNECTION", "app")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .create()
}

#[laravel::test(app = without_provider)]
async fn a_model_boots_on_demand_without_the_provider() -> laravel::Result<()> {
    assert!(Foo::query().count().await.is_err());
    // The default cache directory, `storage/framework/cache`, doesn't exist in this crate.
    assert_eq!(laravel_sushi_rs::boot::<Foo>().await?, Storage::Memory);
    let file = laravel_sushi_rs::cache_path::<Foo>()?;
    assert!(file.parent().unwrap().ends_with("storage/framework/cache"));
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("sushi-sushi-foos-"), "{name}");
    assert_eq!(Foo::query().count().await?, 3);
    Ok(())
}

#[laravel::test]
async fn a_failing_model_stops_the_application_from_booting() {
    #[model(connection = "sushi.broken")]
    pub struct Broken {
        pub id: i64,
    }

    impl Sushi for Broken {
        async fn get_rows() -> laravel::Result<Vec<Row>> {
            Err(laravel::Error::msg("the API is down"))
        }
    }

    let error = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_providers(|providers| {
            providers.add(SushiServiceProvider::new().model::<Broken>());
        })
        .create()
        .boot()
        .await
        .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("the API is down"), "{message}");
    assert!(message.contains("Broken"), "{message}");
}

#[laravel::test(app = sqlite)]
async fn concurrent_builds_of_one_cache_file_both_succeed() -> laravel::Result<()> {
    // PHP ignores the "table already exists" error of a concurrent build; this port builds each
    // file apart and moves it over the cache when it's complete.
    std::fs::remove_file(laravel_sushi_rs::cache_path::<Foo>()?)?;
    let (first, second) = tokio::join!(
        laravel_sushi_rs::refresh::<Foo>(),
        laravel_sushi_rs::refresh::<Foo>()
    );
    assert_eq!(first?, second?);
    assert_eq!(Foo::query().count().await?, 3);
    Ok(())
}

// A cached model's file is one SQLite database behind a pool of connections. laravel-rust 0.4 opens
// its transactions with `BEGIN IMMEDIATE`, so two tasks that read and then write the model take
// turns instead of one failing to upgrade its read lock.
#[laravel::test(app = sqlite)]
async fn concurrent_write_transactions_on_a_cached_model_take_turns() -> laravel::Result<()> {
    cached_file(laravel_sushi_rs::storage::<Foo>()?);
    let connection = laravel_sushi_rs::connection::<Foo>()?;
    let write = |bob: &'static str| {
        let connection = connection.clone();
        async move {
            connection
                .transaction(async |_| {
                    let before = Foo::query().count().await?;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    connection
                        .table("foos")
                        .insert(db::Values::new().set("foo", "new").set("bob", bob))
                        .await?;
                    Ok::<_, laravel::Error>(before)
                })
                .await
        }
    };
    let (first, second) = tokio::join!(write("first"), write("second"));
    let mut counts = [first?, second?];
    counts.sort_unstable();
    assert_eq!(counts, [3, 4]);
    assert_eq!(Foo::query().count().await?, 5);
    Ok(())
}

// laravel-sushi-rs 0.2 stored ULIDs and UUIDs as given and named a cache after the FNV-1a hash of
// the connection, the model's path and its table. A cache of that format must not be reused once
// rows are stored as laravel-rust 0.4 binds them, so the format renames the cache file.
#[laravel::test(app = sqlite)]
async fn caches_of_an_earlier_format_are_not_reused() -> laravel::Result<()> {
    let cache = laravel_sushi_rs::cache_path::<Foo>()?;
    let hash = ["sushi.foos", std::any::type_name::<Foo>(), "foos"]
        .join("\0")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let format_1 = cache
        .parent()
        .unwrap()
        .join(format!("sushi-sushi-foos-{hash:016x}.sqlite"));
    let name = cache.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("sushi-sushi-foos-"), "{name}");
    assert_ne!(cache, format_1);
    assert_eq!(cached_file(laravel_sushi_rs::storage::<Foo>()?), cache);
    Ok(())
}
