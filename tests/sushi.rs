//! The PHP package's `SushiTest`, and the README's behaviours: rows, inferred and declared
//! schemas, keys, timestamps, chunked inserts, and the query builder on a sushi model.

#![allow(missing_docs)]
// Sushi models in tests read their rows the way an application would, often without awaiting.
#![allow(
    clippy::unused_async,
    clippy::unused_async_trait_impl,
    clippy::struct_field_names
)]

mod common;

use common::*;
use laravel::db;
use laravel_sushi_rs::{Storage, Sushi};

#[laravel::test(app = sqlite)]
async fn basic_usage() -> laravel::Result<()> {
    assert_eq!(Foo::query().count().await?, 3);
    assert_eq!(Foo::query().first().await?.unwrap().foo, "bar");
    let lob = Foo::query().filter(Foo::bob.eq("lob")).first().await?;
    assert_eq!(lob.unwrap().bob, "lob");
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn the_query_builder_works_on_the_rows() -> laravel::Result<()> {
    let bazzes = Foo::query()
        .filter(Foo::foo.eq("baz"))
        .order_by(Foo::id.desc())
        .get()
        .await?;
    assert_eq!(ids(&bazzes, |foo| foo.id), [3]);

    let numbers = Number::query()
        .filter(Number::value.gt(240))
        .order_by(Number::value.desc())
        .limit(3)
        .get()
        .await?;
    assert_eq!(ids(&numbers, |number| number.value), [250, 249, 248]);
    assert_eq!(Number::query().sum(Number::value).await?, Some(31_375));

    let page = Number::query()
        .order_by(Number::id)
        .paginate(20)
        .page(3)
        .await?;
    assert_eq!(page.total(), 250);
    assert_eq!(ids(page.items(), |number| number.value)[0], 41);

    assert_eq!(Foo::find(2).await?.unwrap().foo, "bar");
    assert!(Foo::find(4).await?.is_none());
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn columns_get_the_type_of_their_values() -> laravel::Result<()> {
    let row = VaryingType::query().first().await?.unwrap();
    assert_eq!(row.int, 123);
    assert!((row.float - 123.456).abs() < f64::EPSILON);
    assert_eq!(row.date_time, new_year_2020());
    assert_eq!(row.string, "bar");
    assert_eq!(row.null, None);
    assert!(row.flag);
    assert_eq!(row.tags, r#"["a","b"]"#);

    let columns = laravel_sushi_rs::connection::<VaryingType>()?
        .schema()
        .columns("model_with_varying_type_columns")
        .await?;
    let type_of = |name: &str| {
        columns
            .iter()
            .find(|column| column.name == name)
            .unwrap()
            .type_name
            .to_lowercase()
    };
    assert_eq!(type_of("int"), "integer");
    assert_eq!(type_of("float"), "float");
    assert_eq!(type_of("date_time"), "datetime");
    assert_eq!(type_of("string"), "varchar");
    assert_eq!(type_of("null"), "varchar");
    assert_eq!(type_of("flag"), "tinyint(1)");
    assert!(
        columns
            .iter()
            .all(|column| column.nullable || column.name == "id")
    );
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn a_declared_schema_wins_over_the_inferred_types() -> laravel::Result<()> {
    let columns = laravel_sushi_rs::connection::<CustomSchema>()?
        .schema()
        .columns("model_with_custom_schemas")
        .await?;
    let type_of = |name: &str| {
        columns
            .iter()
            .find(|column| column.name == name)
            .map(|column| column.type_name.to_lowercase())
    };
    assert_eq!(type_of("float").as_deref(), Some("varchar"));
    assert_eq!(type_of("string").as_deref(), Some("varchar"));
    assert_eq!(type_of("price").as_deref(), Some("float"));

    // The README's products: prices written as strings, stored as floats.
    let rows = CustomSchema::query()
        .order_by(CustomSchema::price)
        .get()
        .await?;
    assert_eq!(rows[0].float, "1.5");
    assert!((rows[0].price - 9.99).abs() < f64::EPSILON);
    assert!((rows[1].price - 226.99).abs() < f64::EPSILON);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn adds_the_primary_key_when_the_rows_dont_have_it() -> laravel::Result<()> {
    let keys: Vec<i64> = NonStandardKey::query()
        .order_by(NonStandardKey::id)
        .pluck(NonStandardKey::id)
        .await?;
    assert_eq!(keys, [5, 6]);
    assert_eq!(Foo::find(1).await?.unwrap().id, 1);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn string_keys_are_kept_as_given() -> laravel::Result<()> {
    let admin = Role::find("admin".to_owned()).await?.unwrap();
    assert_eq!(admin.label, "Admin");
    let columns = laravel_sushi_rs::connection::<Role>()?
        .schema()
        .columns("roles")
        .await?;
    assert!(columns.iter().all(|column| !column.auto_increment));
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn it_returns_an_empty_collection() -> laravel::Result<()> {
    assert_eq!(Blank::query().count().await?, 0);
    assert_eq!(Currency::query().count().await?, 0);
    let columns = laravel_sushi_rs::connection::<Currency>()?
        .schema()
        .columns("currencies")
        .await?;
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "precision"]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn it_runs_after_migrate() -> laravel::Result<()> {
    let row = AddedOperation::query().first().await?.unwrap();
    assert_eq!(row.column_added, "columnWasAdded");
    let has_index = laravel_sushi_rs::connection::<AddedOperation>()?
        .schema()
        .has_index("added_operations", ["string"])
        .await?;
    assert!(has_index);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn timestamps_are_added_when_the_model_has_them() -> laravel::Result<()> {
    let row = Stamped::query().first().await?.unwrap();
    assert_eq!(row.name, "first");
    assert_eq!(row.created_at, None);

    // A sushi model is a model: it can write to its own database.
    let created = laravel::model::create!(Stamped { name: "second" }).await?;
    assert!(created.created_at.is_some());
    assert_eq!(Stamped::query().count().await?, 2);
    Ok(())
}

// laravel-rust 0.5 keeps an `updated_at` given to `update!`, even the one the model already holds.
#[laravel::test(app = sqlite)]
async fn an_explicit_updated_at_is_kept() -> laravel::Result<()> {
    let explicit = Some(common::new_year_2020());
    let mut row = laravel::model::create!(Stamped {
        name: "old",
        updated_at: explicit
    })
    .await?;
    assert_eq!(row.updated_at, explicit);

    laravel::model::update!(row {
        name: "new",
        updated_at: explicit
    })
    .await?;
    let stored = Stamped::find_or_fail(row.id).await?;
    assert_eq!((stored.name.as_str(), stored.updated_at), ("new", explicit));

    laravel::model::update!(row { name: "newer" }).await?;
    assert_ne!(Stamped::find_or_fail(row.id).await?.updated_at, explicit);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn rows_are_inserted_in_chunks() -> laravel::Result<()> {
    let queries = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = std::sync::Arc::clone(&queries);
    db::listen(move |query| recorded.lock().unwrap().push(query.sql.clone()));
    // Without its cache file, refreshing the model builds it again.
    std::fs::remove_file(laravel_sushi_rs::cache_path::<Number>()?)?;
    laravel_sushi_rs::refresh::<Number>().await?;
    let inserts = queries
        .lock()
        .unwrap()
        .iter()
        .filter(|sql| sql.starts_with("insert into `numbers`"))
        .count();
    assert!(inserts > 0, "{:#?}", queries.lock().unwrap());
    // 250 rows, 7 a statement.
    assert_eq!(inserts, 36);

    assert_eq!(Number::query().count().await?, 250);
    let notes: Vec<Option<String>> = Number::query()
        .filter(Number::value.le(50))
        .order_by(Number::value.desc())
        .limit(2)
        .pluck(Number::note)
        .await?;
    assert_eq!(notes, [Some("50 is round".to_owned()), None]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn the_model_has_its_own_connection() -> laravel::Result<()> {
    // The regular database knows nothing of the sushi tables.
    assert!(!db::default_connection()?.schema().has_table("foos").await?);
    assert!(
        laravel_sushi_rs::connection::<Foo>()?
            .schema()
            .has_table("foos")
            .await?
    );
    assert!(matches!(
        laravel_sushi_rs::storage::<Foo>()?,
        Storage::File(_)
    ));
    // Booting again keeps the database.
    laravel_sushi_rs::boot::<Foo>().await?;
    assert_eq!(Foo::query().count().await?, 3);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn a_model_without_a_connection_fails_to_boot() {
    let error = laravel_sushi_rs::boot::<Dish>().await.unwrap_err();
    assert!(
        error.to_string().contains("must name its own connection"),
        "{error}"
    );
}

impl Sushi for Dish {}

#[laravel::test(app = sqlite)]
async fn the_exists_rule_checks_the_sushi_table() -> laravel::Result<()> {
    use laravel::validation::Validate;

    #[derive(Debug, serde::Deserialize, laravel::validation::Validate)]
    struct Assignment {
        #[validate(exists(Role::id))]
        role: String,
    }

    let valid = Assignment {
        role: "admin".to_owned(),
    };
    assert!(valid.validate().await.is_ok());
    let invalid = Assignment {
        role: "owner".to_owned(),
    };
    assert!(invalid.validate().await.is_err());
    Ok(())
}

#[tokio::test]
async fn sushi_fails_outside_an_application() {
    let errors = [
        laravel_sushi_rs::cache_path::<Foo>().unwrap_err(),
        laravel_sushi_rs::boot::<Foo>().await.unwrap_err(),
        laravel_sushi_rs::refresh::<Foo>().await.unwrap_err(),
        laravel_sushi_rs::storage::<Foo>().unwrap_err(),
        laravel_sushi_rs::connection::<Foo>().unwrap_err(),
    ];
    for error in errors {
        assert!(
            error
                .to_string()
                .contains("running laravel-rust application"),
            "{error}"
        );
    }
}

#[laravel::model::model(connection = "sushi.sparse_rows", table = "sparse_rows")]
pub struct SparseRow {
    pub id: i64,
    pub label: String,
    pub quantity: Option<i64>,
    pub extra: Option<String>,
    pub unused: Option<String>,
}

impl Sushi for SparseRow {
    async fn get_rows() -> laravel::Result<Vec<laravel_sushi_rs::Row>> {
        use laravel_sushi_rs::{Value, row};
        Ok(vec![
            row! { "label" => "first", "quantity" => Value::Null },
            row! { "extra" => "late", "quantity" => 42, "label" => "second" },
        ])
    }

    fn get_schema() -> laravel_sushi_rs::Schema {
        laravel_sushi_rs::Schema::new().column("unused", laravel_sushi_rs::Type::String)
    }
}

#[laravel::test(app = sqlite)]
async fn sparse_rows_preserve_first_seen_order_and_infer_past_nulls() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<SparseRow>().await?;
    let columns = laravel_sushi_rs::connection::<SparseRow>()?
        .schema()
        .columns("sparse_rows")
        .await?;
    assert_eq!(
        columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "label", "quantity", "extra", "unused"]
    );
    assert_eq!(columns[2].type_name.to_lowercase(), "integer");
    let rows = SparseRow::query().order_by(SparseRow::id).get().await?;
    assert_eq!(rows[0].quantity, None);
    assert_eq!(rows[0].extra, None);
    assert_eq!(rows[1].quantity, Some(42));
    assert_eq!(rows[1].extra.as_deref(), Some("late"));
    assert_eq!(rows[1].unused, None);
    Ok(())
}

/// A sushi model keyed by a `Ulid`, whose rows give ULIDs in their canonical uppercase, with a
/// column declared as a ULID and a key that isn't one.
#[laravel::model::model(connection = "sushi.plans")]
pub struct Plan {
    pub id: laravel::str::Ulid,
    pub owner_id: Option<String>,
    pub name: String,
}

impl Sushi for Plan {
    fn rows() -> Option<Vec<laravel_sushi_rs::Row>> {
        Some(vec![
            laravel_sushi_rs::row! {
                "id" => "01ARZ3NDEKTSV4RRFFQ69G5FAV",
                "owner_id" => "01BX5ZZKBKACTAV9WEVGEMMVRZ",
                "name" => "Upper",
            },
            laravel_sushi_rs::row! {
                "id" => "01bx5zzkbkactav9wevgemmvrz",
                "owner_id" => "not a ulid",
                "name" => "Lower",
            },
        ])
    }

    fn get_schema() -> laravel_sushi_rs::Schema {
        laravel_sushi_rs::Schema::new().column("owner_id", laravel_sushi_rs::Type::Ulid)
    }
}

/// A sushi model keyed by a `Uuid`, whose rows give UUIDs in uppercase, with a column declared as
/// a UUID.
#[laravel::model::model(connection = "sushi.tokens")]
pub struct Token {
    pub id: laravel::str::Uuid,
    pub issuer_id: Option<String>,
    pub name: String,
}

impl Sushi for Token {
    fn rows() -> Option<Vec<laravel_sushi_rs::Row>> {
        Some(vec![
            laravel_sushi_rs::row! {
                "id" => "67E55044-10B1-426F-9247-BB680E5FE0C8",
                "issuer_id" => "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11",
                "name" => "Upper",
            },
            laravel_sushi_rs::row! {
                "id" => "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11",
                "issuer_id" => "not a uuid",
                "name" => "Lower",
            },
        ])
    }

    fn get_schema() -> laravel_sushi_rs::Schema {
        laravel_sushi_rs::Schema::new().column("issuer_id", laravel_sushi_rs::Type::Uuid)
    }
}

/// A key wrapping a `Ulid`, which binds as the `Ulid` it wraps but displays otherwise.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, laravel::Newtype,
)]
pub struct PlanKey(laravel::str::Ulid);

impl std::fmt::Display for PlanKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "plan_{}", self.0)
    }
}

/// A sushi model keyed by a `Newtype` over a `Ulid`, whose row gives the key in uppercase.
#[laravel::model::model(connection = "sushi.wrapped_plans")]
pub struct WrappedPlan {
    pub id: PlanKey,
    pub name: String,
}

impl Sushi for WrappedPlan {
    fn rows() -> Option<Vec<laravel_sushi_rs::Row>> {
        Some(vec![laravel_sushi_rs::row! {
            "id" => "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "name" => "Wrapped",
        }])
    }
}

// laravel-rust 0.4 binds a `Ulid` in lowercase, and SQLite compares text by case: a row's
// uppercase ULID must be stored as the framework binds it, or `find` misses it.
#[laravel::test(app = sqlite)]
async fn ulid_and_uuid_keys_are_stored_as_the_framework_binds_them() -> laravel::Result<()> {
    laravel_sushi_rs::boot::<Plan>().await?;
    laravel_sushi_rs::boot::<Token>().await?;

    let upper: laravel::str::Ulid = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse()?;
    assert_eq!(Plan::find(upper).await?.unwrap().name, "Upper");
    let lower: laravel::str::Ulid = "01BX5ZZKBKACTAV9WEVGEMMVRZ".parse()?;
    assert_eq!(Plan::find(lower).await?.unwrap().name, "Lower");
    let owned = Plan::query()
        .filter(Plan::owner_id.eq(lower.to_string()))
        .pluck(Plan::name)
        .await?;
    assert_eq!(owned, ["Upper"]);
    // A value that isn't a ULID is stored as given.
    let other = Plan::query()
        .filter(Plan::owner_id.eq("not a ulid"))
        .pluck(Plan::name)
        .await?;
    assert_eq!(other, ["Lower"]);

    let token: laravel::str::Uuid = "67E55044-10B1-426F-9247-BB680E5FE0C8".parse()?;
    assert_eq!(Token::find(token).await?.unwrap().name, "Upper");
    let issuer: laravel::str::Uuid = "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11".parse()?;
    let by_issuer = Token::query()
        .filter(Token::issuer_id.eq(issuer.to_string()))
        .pluck(Token::name)
        .await?;
    assert_eq!(by_issuer, ["Upper"]);
    let other = Token::query()
        .filter(Token::issuer_id.eq("not a uuid"))
        .pluck(Token::name)
        .await?;
    assert_eq!(other, ["Lower"]);

    // A `Newtype` key is stored as the value it wraps binds, not as it displays.
    laravel_sushi_rs::boot::<WrappedPlan>().await?;
    let wrapped = PlanKey(upper);
    assert_eq!(WrappedPlan::find(wrapped).await?.unwrap().name, "Wrapped");
    Ok(())
}
