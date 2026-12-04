//! Relations between sushi models and regular models on SQLite. `tests/servers.rs` runs the same
//! checks with the regular models on PostgreSQL and MySQL.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use common::relations;
use common::*;

#[laravel::test(app = sqlite)]
async fn a_regular_model_relates_to_a_sushi_model() -> laravel::Result<()> {
    relations::regular_to_sushi().await
}

#[laravel::test(app = sqlite)]
async fn a_sushi_model_relates_to_a_regular_model_that_names_its_connection() -> laravel::Result<()>
{
    relations::sushi_to_named_regular().await
}

#[laravel::test(app = sqlite)]
async fn a_sushi_model_relates_to_another_sushi_model() -> laravel::Result<()> {
    relations::sushi_to_sushi().await
}

#[laravel::test(app = sqlite)]
async fn a_relation_to_a_model_on_the_unnamed_default_connection_fails() -> laravel::Result<()> {
    relations::sushi_to_unnamed_regular_runs_on_the_sushi_connection().await
}

#[laravel::test(app = sqlite)]
async fn filters_by_related_rows_fail_across_databases() -> laravel::Result<()> {
    relations::filters_by_related_rows_fail_across_databases().await
}
