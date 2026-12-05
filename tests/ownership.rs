//! A sushi model's connection is its own: a failed build registers nothing and keeps the
//! previous database, and a model never takes over a connection the application or another sushi
//! model registered.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};

use common::{User, sqlite};
use laravel::db;
use laravel::model::model;
use laravel_sushi_rs::{Row, Storage, Sushi, row};

static FAIL: AtomicBool = AtomicBool::new(true);

#[model(connection = "sushi.flaky")]
pub struct Flaky {
    pub id: i64,
    pub name: String,
}

impl Sushi for Flaky {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        if FAIL.load(Ordering::SeqCst) {
            return Err(laravel::Error::msg("the rows are unavailable"));
        }
        Ok(vec![row! { "name" => "one" }, row! { "name" => "two" }])
    }
}

fn registered(name: &str) -> bool {
    db::manager()
        .connection_names()
        .iter()
        .any(|known| known == name)
}

#[laravel::test(app = sqlite)]
async fn a_failed_build_registers_nothing_and_keeps_the_previous_rows() -> laravel::Result<()> {
    FAIL.store(true, Ordering::SeqCst);
    assert!(laravel_sushi_rs::boot::<Flaky>().await.is_err());
    assert!(!registered("sushi.flaky"));

    // The failed boot can be retried.
    FAIL.store(false, Ordering::SeqCst);
    laravel_sushi_rs::boot::<Flaky>().await?;
    assert_eq!(Flaky::query().count().await?, 2);

    // A failed refresh keeps the database it would have replaced.
    FAIL.store(true, Ordering::SeqCst);
    assert!(laravel_sushi_rs::refresh::<Flaky>().await.is_err());
    assert_eq!(Flaky::query().count().await?, 2);
    Ok(())
}

#[model(connection = "app")]
pub struct Squatter {
    pub id: i64,
    pub name: String,
}

impl Sushi for Squatter {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(vec![row! { "name" => "one" }])
    }
}

#[laravel::test(app = sqlite)]
async fn a_model_never_takes_over_the_applications_connection() -> laravel::Result<()> {
    let users = User::query().count().await?;
    for result in [
        laravel_sushi_rs::boot::<Squatter>().await,
        laravel_sushi_rs::refresh::<Squatter>().await,
    ] {
        let error = result.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("already registered by the application"),
            "{error}"
        );
    }
    // The application's database is untouched.
    assert!(db::connection("app")?.schema().has_table("users").await?);
    assert!(
        !db::connection("app")?
            .schema()
            .has_table("squatters")
            .await?
    );
    assert_eq!(User::query().count().await?, users);
    Ok(())
}

#[model(connection = "sushi.shared")]
pub struct First {
    pub id: i64,
    pub name: String,
}

impl Sushi for First {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(vec![row! { "name" => "one" }, row! { "name" => "two" }])
    }
}

#[model(connection = "sushi.shared")]
pub struct Second {
    pub id: i64,
    pub name: String,
}

impl Sushi for Second {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(vec![row! { "name" => "three" }])
    }
}

#[laravel::test(app = sqlite)]
async fn two_models_never_share_a_connection() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<First>().await?;
    for result in [
        laravel_sushi_rs::boot::<Second>().await,
        laravel_sushi_rs::refresh::<Second>().await,
    ] {
        let error = result.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("already used by another sushi model"),
            "{error}"
        );
    }
    assert_eq!(First::query().count().await?, 2);
    // Booting the first model again keeps its database.
    laravel_sushi_rs::boot::<First>().await?;
    assert_eq!(First::query().count().await?, 2);
    Ok(())
}

#[model(connection = "sushi.dropped")]
pub struct Dropped {
    pub id: i64,
    pub name: String,
}

impl Sushi for Dropped {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(vec![row! { "name" => "one" }, row! { "name" => "two" }])
    }
}

#[laravel::test(app = sqlite)]
async fn refresh_rebuilds_a_dropped_table() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<Dropped>().await?;
    laravel_sushi_rs::connection::<Dropped>()?
        .schema()
        .drop("droppeds")
        .await?;
    laravel_sushi_rs::refresh::<Dropped>().await?;
    assert_eq!(Dropped::query().count().await?, 2);
    Ok(())
}

static SLOW_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[model(connection = "sushi.slow")]
pub struct Slow {
    pub id: i64,
    pub name: String,
}

impl Sushi for Slow {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        SLOW_READS.fetch_add(1, Ordering::SeqCst);
        // Leaves the other boot time to look at the connection while this one builds.
        tokio::task::yield_now().await;
        Ok((0..250)
            .map(|n| row! { "name" => format!("row {n}") })
            .collect())
    }

    fn sushi_insert_chunk_size() -> usize {
        10
    }
}

#[laravel::test(app = sqlite)]
async fn concurrent_boots_wait_for_the_build_in_flight() -> laravel::Result<()> {
    let (first, second) = tokio::join!(
        laravel_sushi_rs::boot::<Slow>(),
        laravel_sushi_rs::boot::<Slow>()
    );
    assert_eq!(first?, second?);
    assert_eq!(Slow::query().count().await?, 250);
    // The second boot found the model booted, and read no rows.
    assert_eq!(SLOW_READS.load(Ordering::SeqCst), 1);
    Ok(())
}

static GROWN: AtomicBool = AtomicBool::new(false);

#[model(connection = "sushi.growing")]
pub struct Growing {
    pub id: i64,
    pub name: String,
}

impl Sushi for Growing {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        let count = if GROWN.load(Ordering::SeqCst) {
            300
        } else {
            250
        };
        Ok((0..count)
            .map(|n| row! { "name" => format!("row {n}") })
            .collect())
    }

    fn sushi_insert_chunk_size() -> usize {
        10
    }
}

#[laravel::test(app = sqlite)]
async fn queries_during_a_refresh_see_the_old_rows_or_the_new_ones() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<Growing>().await?;
    GROWN.store(true, Ordering::SeqCst);

    let done = std::sync::Arc::new(AtomicBool::new(false));
    let reader = laravel::task::spawn({
        let done = std::sync::Arc::clone(&done);
        async move {
            let mut counts = Vec::new();
            while !done.load(Ordering::SeqCst) {
                counts.push(Growing::query().count().await?);
                tokio::task::yield_now().await;
            }
            Ok::<_, laravel::Error>(counts)
        }
    });
    tokio::task::yield_now().await;
    laravel_sushi_rs::refresh::<Growing>().await?;
    done.store(true, Ordering::SeqCst);

    let counts = reader.await.unwrap()?;
    assert!(
        counts.iter().all(|count| *count == 250 || *count == 300),
        "{counts:?}"
    );
    assert_eq!(Growing::query().count().await?, 300);
    Ok(())
}

#[model(connection = "sushi.cancelled")]
pub struct Cancelled {
    pub id: i64,
    pub name: String,
}

impl Sushi for Cancelled {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok((0..5_000)
            .map(|n| row! { "name" => format!("row {n}") })
            .collect())
    }

    fn sushi_insert_chunk_size() -> usize {
        1
    }
}

#[laravel::test(app = sqlite)]
async fn a_cancelled_first_boot_registers_nothing() -> laravel::Result<()> {
    let boot = laravel_sushi_rs::boot::<Cancelled>();
    if tokio::time::timeout(std::time::Duration::from_millis(1), boot)
        .await
        .is_err()
    {
        assert!(!registered("sushi.cancelled"));
    }
    laravel_sushi_rs::boot::<Cancelled>().await?;
    assert_eq!(Cancelled::query().count().await?, 5_000);
    Ok(())
}

static DUPLICATE_KEYS: AtomicBool = AtomicBool::new(false);

#[model(connection = "sushi.fallback")]
pub struct Fallback {
    pub id: i64,
    pub name: String,
}

impl Sushi for Fallback {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        let id = if DUPLICATE_KEYS.load(Ordering::SeqCst) {
            1
        } else {
            2
        };
        Ok(vec![
            row! { "id" => 1, "name" => "one" },
            row! { "id" => id, "name" => "two" },
        ])
    }

    fn sushi_should_cache() -> bool {
        true
    }
}

#[laravel::test(app = sqlite)]
async fn a_failed_fallback_to_memory_keeps_the_cache_file() -> laravel::Result<()> {
    let file = laravel_sushi_rs::cache_path::<Fallback>()?;
    assert_eq!(
        laravel_sushi_rs::boot::<Fallback>().await?,
        Storage::File(file.clone())
    );

    // With the cache directory gone, a refresh falls back to memory, and its rows fail to insert.
    let directory = file.parent().unwrap().to_owned();
    let kept = directory.with_extension("kept");
    std::fs::rename(&directory, &kept)?;
    DUPLICATE_KEYS.store(true, Ordering::SeqCst);
    assert!(laravel_sushi_rs::refresh::<Fallback>().await.is_err());
    std::fs::rename(&kept, &directory)?;

    assert_eq!(
        laravel_sushi_rs::storage::<Fallback>()?,
        Storage::File(file)
    );
    assert_eq!(Fallback::query().count().await?, 2);
    Ok(())
}

mod billing {
    use laravel::model::model;
    use laravel_sushi_rs::{Row, Sushi, row};

    #[model(connection = "sushi.statuses")]
    pub struct Status {
        pub id: i64,
        pub name: String,
    }

    impl Sushi for Status {
        async fn get_rows() -> laravel::Result<Vec<Row>> {
            Ok(vec![row! { "name" => "paid" }])
        }
    }
}

mod shipping {
    use laravel::model::model;
    use laravel_sushi_rs::{Row, Sushi, row};

    #[model(connection = "sushi.statuses")]
    pub struct Status {
        pub id: i64,
        pub name: String,
    }

    impl Sushi for Status {
        async fn get_rows() -> laravel::Result<Vec<Row>> {
            Ok(vec![row! { "name" => "sent" }, row! { "name" => "lost" }])
        }
    }
}

#[laravel::test(app = sqlite)]
async fn models_named_alike_in_two_modules_never_share_a_database() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<billing::Status>().await?;
    let error = laravel_sushi_rs::boot::<shipping::Status>()
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("already used by another sushi model"),
        "{error}"
    );
    assert_eq!(billing::Status::query().count().await?, 1);
    Ok(())
}
