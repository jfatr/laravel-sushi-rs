//! Sushi models next to regular models on PostgreSQL and MySQL: the relations between the two
//! cross from the server to SQLite and back, also when the server's connection drops. These tests need a server, so they're ignored by
//! default. Point a variable at an empty database and run them one at a time:
//!
//! ```sh
//! DATABASE_URL_PGSQL=postgres://root@127.0.0.1:5433/rs_sushi \
//!     cargo test --features database-postgres --test servers pgsql -- --ignored --test-threads=1
//! DATABASE_URL_MYSQL=mysql://root@127.0.0.1:3306/rs_sushi \
//!     cargo test --features database-mysql --test servers mysql -- --ignored --test-threads=1
//! ```

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

#[cfg(any(feature = "database-postgres", feature = "database-mysql"))]
use common::*;
#[cfg(any(feature = "database-postgres", feature = "database-mysql"))]
use common::{lost_connection, relations};

#[cfg(any(feature = "database-postgres", feature = "database-mysql"))]
async fn every_relation() -> laravel::Result<()> {
    // The regular tables are on the server, and the sushi tables aren't.
    let app = laravel::db::default_connection()?;
    assert!(app.schema().has_table("users").await?);
    assert!(!app.schema().has_table("roles").await?);
    assert_eq!(Foo::query().count().await?, 3);

    relations::regular_to_sushi().await?;
    relations::sushi_to_named_regular().await?;
    relations::sushi_to_sushi().await?;
    relations::sushi_to_unnamed_regular_runs_on_the_sushi_connection().await?;
    relations::filters_by_related_rows_fail_across_databases().await
}

#[cfg(feature = "database-postgres")]
#[laravel::test(app = pgsql)]
#[ignore = "needs a PostgreSQL server in DATABASE_URL_PGSQL"]
async fn pgsql_relations() -> laravel::Result<()> {
    assert_eq!(
        laravel::db::default_connection()?.driver(),
        laravel::db::Driver::Postgres
    );
    every_relation().await
}

#[cfg(feature = "database-mysql")]
#[laravel::test(app = mysql)]
#[ignore = "needs a MySQL server in DATABASE_URL_MYSQL"]
async fn mysql_relations() -> laravel::Result<()> {
    assert_eq!(
        laravel::db::default_connection()?.driver(),
        laravel::db::Driver::MySql
    );
    every_relation().await
}

#[cfg(feature = "database-postgres")]
#[laravel::test(app = lost_connection::unrefreshed)]
#[ignore = "needs a PostgreSQL server in DATABASE_URL_PGSQL"]
async fn pgsql_relations_survive_a_lost_connection() -> laravel::Result<()> {
    lost_connection::relations_survive(&server_url("DATABASE_URL_PGSQL")).await
}

#[cfg(feature = "database-mysql")]
#[laravel::test(app = lost_connection::unrefreshed)]
#[ignore = "needs a MySQL server in DATABASE_URL_MYSQL"]
async fn mysql_relations_survive_a_lost_connection() -> laravel::Result<()> {
    lost_connection::relations_survive(&server_url("DATABASE_URL_MYSQL")).await
}
