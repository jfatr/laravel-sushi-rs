//! The PHP tests' `Bar`: rows read at runtime aren't cached, so booting the model again reads
//! them again. It counts the reads in a static, so it has this file to itself.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};

use common::sqlite;
use laravel::model::model;
use laravel_sushi_rs::{Row, Storage, Sushi, row};

static HAS_BEEN_ACCESSED_BEFORE: AtomicBool = AtomicBool::new(false);

#[model(connection = "sushi.bars")]
pub struct Bar {
    pub id: i64,
    pub foo: String,
    pub bob: String,
}

impl Sushi for Bar {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        let mut rows = vec![
            row! { "foo" => "bar", "bob" => "lob" },
            row! { "foo" => "baz", "bob" => "law" },
        ];
        if HAS_BEEN_ACCESSED_BEFORE.swap(true, Ordering::SeqCst) {
            rows.push(row! { "foo" => "baz", "bob" => "law" });
        }
        Ok(rows)
    }
}

#[laravel::test(app = sqlite)]
async fn models_using_get_rows_arent_cached() -> laravel::Result<()> {
    assert_eq!(laravel_sushi_rs::boot::<Bar>().await?, Storage::Memory);
    assert_eq!(Bar::query().count().await?, 2);
    let lob = Bar::query().filter(Bar::bob.eq("lob")).first().await?;
    assert_eq!(lob.unwrap().foo, "bar");

    // PHP's `resetStatics()`.
    laravel_sushi_rs::refresh::<Bar>().await?;
    assert_eq!(Bar::query().count().await?, 3);
    Ok(())
}
