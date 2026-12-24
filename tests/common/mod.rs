#![allow(dead_code)]

pub mod lost_connection;
pub mod relations;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::Application;
use laravel::db::{self, schema::Blueprint};
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, HasMany, model};
use laravel::time::Timestamp;
use laravel_sushi_rs::{Row, Schema, Sushi, SushiServiceProvider, Type, row};

// --- Sushi models, after the PHP package's tests ---------------------------------------------

#[model(connection = "sushi.foos")]
pub struct Foo {
    pub id: i64,
    pub foo: String,
    pub bob: String,
}

impl Sushi for Foo {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "foo" => "bar", "bob" => "lob" },
            row! { "foo" => "bar", "bob" => "lob" },
            row! { "foo" => "baz", "bob" => "law" },
        ])
    }
}

#[model(
    connection = "sushi.non_standard_keys",
    table = "model_with_non_standard_keys"
)]
pub struct NonStandardKey {
    pub id: i64,
    pub foo: String,
    pub bob: String,
}

impl Sushi for NonStandardKey {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "id" => 5, "foo" => "bar", "bob" => "lob" },
            row! { "id" => 6, "foo" => "baz", "bob" => "law" },
        ])
    }
}

pub fn new_year_2020() -> Timestamp {
    "2020-01-01T00:00:00Z".parse().unwrap()
}

#[model(
    connection = "sushi.varying",
    table = "model_with_varying_type_columns"
)]
pub struct VaryingType {
    pub id: i64,
    pub int: i64,
    pub float: f64,
    pub date_time: Timestamp,
    pub string: String,
    pub null: Option<String>,
    pub flag: bool,
    pub tags: String,
}

impl Sushi for VaryingType {
    // Rows read at runtime, as PHP's `getRows()`.
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(vec![row! {
            "int" => 123,
            "float" => 123.456,
            "date_time" => new_year_2020(),
            "string" => "bar",
            "null" => None::<String>,
            "flag" => true,
            "tags" => Row::from_json(serde_json::json!({ "tags": ["a", "b"] }))?
                .get("tags")
                .cloned()
                .unwrap(),
        }])
    }
}

#[model(
    connection = "sushi.custom_schema",
    table = "model_with_custom_schemas"
)]
pub struct CustomSchema {
    pub id: i64,
    pub float: String,
    pub string: String,
    pub price: f64,
}

impl Sushi for CustomSchema {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "float" => 123.456, "string" => "foo", "price" => "226.99" },
            row! { "float" => 1.5, "string" => "bar", "price" => "9.99" },
        ])
    }

    fn get_schema() -> Schema {
        Schema::new()
            .column("float", Type::String)
            .column("price", Type::Float)
    }
}

#[model(connection = "sushi.added_operations")]
pub struct AddedOperation {
    pub id: i64,
    pub string: String,
    pub column_added: String,
}

impl Sushi for AddedOperation {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![row! { "string" => "foo" }])
    }

    fn after_migrate(table: &mut Blueprint) {
        table.string("column_added").default("columnWasAdded");
        table.index("string");
    }
}

#[model(connection = "sushi.blanks")]
pub struct Blank {
    pub id: i64,
    pub name: String,
}

impl Sushi for Blank {
    fn rows() -> Option<Vec<Row>> {
        Some(Vec::new())
    }

    fn get_schema() -> Schema {
        Schema::new()
            .column("id", Type::Integer)
            .column("name", Type::String)
    }
}

#[model(connection = "sushi.currencies")]
pub struct Currency {
    pub id: i64,
    pub name: String,
    pub precision: f64,
}

impl Sushi for Currency {
    // An API that returned nothing: the schema alone builds the table.
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        Ok(Vec::new())
    }

    fn get_schema() -> Schema {
        Schema::new()
            .column("name", Type::String)
            .column("precision", Type::Float)
    }
}

#[model(connection = "sushi.stamped")]
pub struct Stamped {
    pub id: i64,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl Sushi for Stamped {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![row! { "name" => "first" }])
    }
}

#[model(connection = "sushi.numbers")]
pub struct Number {
    pub id: i64,
    pub value: i64,
    pub note: Option<String>,
}

impl Sushi for Number {
    fn rows() -> Option<Vec<Row>> {
        // More rows than one insert carries, and a column that only later rows have.
        Some(
            (1..=250_i64)
                .map(|value| {
                    let row = row! { "value" => value };
                    if value % 50 == 0 {
                        row.set("note", format!("{value} is round"))
                    } else {
                        row
                    }
                })
                .collect(),
        )
    }

    fn sushi_insert_chunk_size() -> usize {
        7
    }
}

// --- Relations between sushi models and regular ones ----------------------------------------

/// A sushi model with string keys, as the README's "Handling String-based Primary Keys".
#[model(connection = "sushi.roles")]
pub struct Role {
    pub id: String,
    pub label: String,
    #[has_many]
    pub users: HasMany<User>,
    #[has_many]
    pub permissions: HasMany<Permission>,
}

impl Sushi for Role {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "id" => "admin", "label" => "Admin" },
            row! { "id" => "manager", "label" => "Manager" },
            row! { "id" => "user", "label" => "User" },
        ])
    }
}

/// A sushi model that belongs to another sushi model, on another connection.
#[model(connection = "sushi.permissions")]
pub struct Permission {
    pub id: i64,
    pub role_id: String,
    pub ability: String,
    #[belongs_to]
    pub role: BelongsTo<Role>,
}

impl Sushi for Permission {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "role_id" => "admin", "ability" => "delete" },
            row! { "role_id" => "admin", "ability" => "edit" },
            row! { "role_id" => "manager", "ability" => "edit" },
        ])
    }
}

/// The PHP tests' `Ingredient`: a sushi model that belongs to regular models.
#[model(connection = "sushi.ingredients")]
pub struct Ingredient {
    pub id: i64,
    pub kind: String,
    pub maki_id: i64,
    pub dish_id: i64,
    #[belongs_to]
    pub maki: BelongsTo<Maki>,
    #[belongs_to]
    pub dish: BelongsTo<Dish>,
}

impl Sushi for Ingredient {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "id" => 1, "kind" => "salmon", "maki_id" => 1, "dish_id" => 1 },
            row! { "id" => 2, "kind" => "avocado", "maki_id" => 1, "dish_id" => 1 },
            row! { "id" => 3, "kind" => "cucumber", "maki_id" => 2, "dish_id" => 2 },
        ])
    }
}

/// A regular model that names the default connection (`app`), so the queries of a sushi
/// model's relations to it don't run on the sushi model's connection.
#[model(connection = "app")]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role_id: Option<String>,
    #[belongs_to]
    pub role: BelongsTo<Option<Role>>,
}

/// The PHP tests' `Maki`, a regular model that names the default connection.
#[model(connection = "app")]
pub struct Maki {
    pub id: i64,
    pub kind: String,
    #[has_many]
    pub ingredients: HasMany<Ingredient>,
}

/// A regular model on the default connection that doesn't name it.
#[model]
pub struct Dish {
    pub id: i64,
    pub name: String,
    #[has_many]
    pub ingredients: HasMany<Ingredient>,
}

db::migrations!(pub fn migrations = "tests/migrations");

pub async fn seed() -> laravel::Result<()> {
    // Explicit keys, because a server's sequences keep counting across refreshed tests.
    for (id, kind) in [(1_i64, "California"), (2, "Philadelphia")] {
        db::table("makis")
            .insert(db::Values::new().set("id", id).set("kind", kind))
            .await?;
    }
    for (id, name) in [(1_i64, "Lunch"), (2, "Dinner")] {
        db::table("dishes")
            .insert(db::Values::new().set("id", id).set("name", name))
            .await?;
    }
    let users = [
        (1_i64, "Ann", Some("admin")),
        (2, "Bob", Some("manager")),
        (3, "Cid", Some("admin")),
        (4, "Dee", None),
    ];
    for (id, name, role_id) in users {
        db::table("users")
            .insert(
                db::Values::new()
                    .set("id", id)
                    .set("name", name)
                    .set("role_id", role_id),
            )
            .await?;
    }
    Ok(())
}

/// Every sushi model of these tests, except the ones a test boots itself.
pub fn sushi() -> SushiServiceProvider {
    SushiServiceProvider::new()
        .model::<Foo>()
        .model::<NonStandardKey>()
        .model::<VaryingType>()
        .model::<CustomSchema>()
        .model::<AddedOperation>()
        .model::<Blank>()
        .model::<Currency>()
        .model::<Stamped>()
        .model::<Number>()
        .model::<Role>()
        .model::<Permission>()
        .model::<Ingredient>()
}

/// A directory of its own for one test's cache files, in Cargo's temporary directory.
pub fn cache_directory() -> PathBuf {
    static DIRECTORIES: AtomicU64 = AtomicU64::new(0);
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "sushi-cache-{}-{}",
        std::process::id(),
        DIRECTORIES.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// An application whose default connection is named `app` and points at `url`, with the regular
/// models' tables, their rows, and every sushi model cached in a directory of the test's own.
pub fn configure(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "app")
        .with_env("DATABASE_URL", url)
        .with_env(
            "SUSHI_CACHE_PATH",
            cache_directory().to_string_lossy().as_ref(),
        )
        .with_migrations(migrations())
        .refresh_database()
        .seed(seed)
        .with_providers(|providers| {
            providers.add(sushi());
        })
}

/// The application on an in-memory SQLite database.
pub fn sqlite() -> Application {
    configure("sqlite::memory:").create()
}

/// The server that the environment variable `variable` points at.
pub fn server_url(variable: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| panic!("set {variable} to run this test"))
}

/// The application on the server that the environment variable `variable` points at.
pub fn server(variable: &str) -> Application {
    configure(&server_url(variable)).create()
}

pub fn pgsql() -> Application {
    server("DATABASE_URL_PGSQL")
}

pub fn mysql() -> Application {
    server("DATABASE_URL_MYSQL")
}

pub fn ids<M>(models: &[M], key: impl Fn(&M) -> i64) -> Vec<i64> {
    models.iter().map(key).collect()
}
