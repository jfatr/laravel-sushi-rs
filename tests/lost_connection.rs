//! A sushi model keeps its rows when the framework replaces its connection: laravel-rust pings a
//! connection that was idle for over a second (a minute before 0.5), and a query dropped during
//! the ping closes it, which destroys an in-memory database.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use std::future::IntoFuture;
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Waker};
use std::time::Duration;

use common::lost_connection::unrefreshed;
use common::{Foo, new_year_2020};
use laravel::db::schema::Blueprint;
use laravel::model::{create, model};
use laravel::time::Timestamp;
use laravel_sushi_rs::{Row, Storage, Sushi, connection};

static READS: AtomicUsize = AtomicUsize::new(0);

/// A model in memory whose values and names are hard to write as SQL.
#[model(connection = "sushi.volatile", table = "it's \"volatile\"")]
pub struct Volatile {
    pub id: i64,
    pub text: Option<String>,
    pub float: f64,
    pub flag: bool,
    pub at: Timestamp,
    pub tags: String,
    pub added: String,
}

fn texts() -> Vec<Option<String>> {
    ["it's; -- \"quoted\"\n", "nul \0 é", "", "1e3"]
        .map(|text| Some(text.to_owned()))
        .into_iter()
        .chain([None])
        .collect()
}

impl Sushi for Volatile {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        READS.fetch_add(1, Ordering::SeqCst);
        Ok(texts()
            .into_iter()
            .zip([0.1 + 0.2, f64::MAX, f64::INFINITY, -1.5, 5e-324])
            .enumerate()
            .map(|(index, (text, float))| {
                let row = Row::from_json(serde_json::json!({ "tags": ["a", { "b": "it's" }] }));
                row.unwrap()
                    .set("id", 10 + i64::try_from(index).unwrap())
                    .set("text", text)
                    .set("float", float)
                    .set("flag", index % 2 == 0)
                    .set("at", new_year_2020())
            })
            .collect())
    }

    fn after_migrate(table: &mut Blueprint) {
        table.string("added").default("it's added");
        table.index("float");
    }
}

/// Drops a query while the pool pings the connection, as a request the client abandons does.
async fn abandon_a_query_during_the_ping() {
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let mut query = pin!(Volatile::query().count().into_future());
    assert!(
        query
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
}

async fn assert_intact() -> laravel::Result<()> {
    let rows = Volatile::query().order_by(Volatile::id).get().await?;
    let read: Vec<Option<String>> = rows.iter().map(|row| row.text.clone()).collect();
    assert_eq!(read, texts());
    let floats: Vec<u64> = rows.iter().map(|row| row.float.to_bits()).collect();
    assert_eq!(
        floats,
        [0.1 + 0.2, f64::MAX, f64::INFINITY, -1.5, 5e-324].map(f64::to_bits)
    );
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.id, 10 + i64::try_from(index).unwrap());
        assert_eq!(row.flag, index % 2 == 0);
        assert_eq!(row.at, new_year_2020());
        assert_eq!(row.tags, r#"["a",{"b":"it's"}]"#);
        assert_eq!(row.added, "it's added");
    }
    let schema = connection::<Volatile>()?;
    assert!(
        schema
            .schema()
            .has_index("it's \"volatile\"", ["float"])
            .await?
    );
    Ok(())
}

#[laravel::test(app = unrefreshed)]
async fn an_in_memory_model_keeps_its_rows_when_its_connection_is_replaced() -> laravel::Result<()>
{
    assert_eq!(laravel_sushi_rs::boot::<Volatile>().await?, Storage::Memory);
    assert_intact().await?;

    abandon_a_query_during_the_ping().await;
    assert_intact().await?;

    connection::<Volatile>()?.disconnect();
    assert_intact().await?;

    // The rows come from the boot, not from reading them again, and the keys go on after them.
    assert_eq!(READS.load(Ordering::SeqCst), 1);
    let created = create!(Volatile {
        text: Some("new".to_owned()),
        float: 1.0,
        flag: true,
        at: new_year_2020(),
        tags: "[]",
        added: "",
    })
    .await?;
    assert_eq!(created.id, 15);

    // The model's writes stay while its connection does, however long it's idle.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert_eq!(Volatile::query().count().await?, 6);
    Ok(())
}

#[laravel::test(app = unrefreshed)]
async fn a_cached_model_keeps_its_rows_and_writes_when_its_connection_is_replaced()
-> laravel::Result<()> {
    assert!(matches!(
        laravel_sushi_rs::boot::<Foo>().await?,
        Storage::File(_)
    ));
    create!(Foo {
        foo: "new",
        bob: "new"
    })
    .await?;
    connection::<Foo>()?.disconnect();
    assert_eq!(Foo::query().count().await?, 4);
    Ok(())
}
