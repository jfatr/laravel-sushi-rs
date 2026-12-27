# laravel-sushi-rs

Models whose rows come from an array, for [laravel-rust](https://docs.rs/laravel-rust), ported from
[`calebporzio/sushi`](https://github.com/calebporzio/sushi), "Eloquent's missing array driver".

Sometimes you want a model without a table to maintain: states, countries, roles, plans, settings,
fixtures. A sushi model is a regular `#[model]` whose rows you write in the code, or read from a
file or an API. Sushi gives it an SQLite database of its own, creates its table from the rows, and
inserts them. Every query, relation, and pagination method then works on the model as on any table.

```toml
[dependencies]
laravel = { package = "laravel-rust", version = "0.7", features = ["database-postgres"] }
laravel-sushi-rs = "0.5"
```

For Laravel Rust 0.5 applications, keep `laravel-sushi-rs` on the 0.4.x series.

Requires Rust 1.99 and laravel-rust 0.7. The dependency on laravel-rust is a caret requirement,
so it combines with any 0.7.x application. An application still on laravel-rust 0.4 uses
`laravel-sushi-rs = "0.3"`, and one on 0.3 uses `"0.2"`. Cache files that 0.3 built are reused when
they're up to date; those of 0.2 are not, and can be deleted. Sushi models always live in SQLite, so
the crate enables laravel-rust's `database-sqlite` feature itself; your regular models may stay on
PostgreSQL, MySQL, MariaDB, or SQLite.

## Example

A sushi model names a connection of its own, which sushi registers, and implements `Sushi`:

```rust,ignore
use laravel::model::model;
use laravel_sushi_rs::{Row, Sushi, row};

#[model(connection = "sushi.states")]
pub struct State {
    pub id: i64,
    pub abbr: String,
    pub name: String,
}

impl Sushi for State {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "abbr" => "NY", "name" => "New York" },
            row! { "abbr" => "CA", "name" => "California" },
        ])
    }
}
```

Register the provider with the models it boots, in `src/app.rs`:

```rust,ignore
use laravel_sushi_rs::SushiServiceProvider;

Application::configure().with_providers(|providers| {
    providers.add(SushiServiceProvider::new().model::<State>().model::<Role>());
})
```

Now use the model anywhere, as if it had a table with those rows:

```rust,ignore
let new_york = State::query().filter(State::abbr.eq("NY")).first().await?;
let page = State::query().order_by(State::name).paginate(15).await?;
```

Without the provider, boot a model yourself before its first query, with
`laravel_sushi_rs::boot::<State>().await?`. Booting a model the application already booted does
nothing, and a boot that starts while another builds the same model waits for it. A sushi model's
connection is its own: booting fails when the application, or another sushi model, already
registered a connection of that name.

### Relations

A regular model relates to a sushi model as to any other model. Its relation's queries run on the
sushi model's connection, since the sushi model names it:

```rust,ignore
#[model(connection = "sushi.roles")]
pub struct Role {
    pub id: i64,
    pub label: String,
    #[has_many]
    pub users: HasMany<User>,
}

impl Sushi for Role {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "id" => 1, "label" => "admin" },
            row! { "id" => 2, "label" => "manager" },
            row! { "id" => 3, "label" => "user" },
        ])
    }
}

#[model(connection = "app")] // see below
pub struct User {
    pub id: i64,
    pub role_id: i64,
    #[belongs_to]
    pub role: BelongsTo<Role>,
}

let role = user.role().first().await?;                       // lazy
let users = User::query().with(User::role).get().await?;     // eager
user.load(User::role).await?;                                // into a model you have
let admins = role.users().get().await?;                      // from the sushi side
```

> [!IMPORTANT]
> laravel-rust runs a model's relation queries on the connection the model was read from, unless
> the related model names its own. A sushi model is read from its sushi connection, so its
> relations to a regular model on the *unnamed* default connection query the sushi database, where
> that table doesn't exist. Eloquent's sushi avoids it by overriding `newRelatedInstance`, which
> laravel-rust has no equivalent of. Give the regular models that a sushi model relates to the
> name of their connection, `#[model(connection = "app")]`, and name the default connection the
> same with `DB_CONNECTION=app` (the driver comes from `DATABASE_URL`'s scheme). Relations from a
> regular model to a sushi model, and between sushi models, need nothing.

As the PHP package warns for `whereHas`, the filters by related rows (`has`, `has_where`,
`doesnt_have`, ...) compile to one query that spans both tables, which can't work across two
databases.

### Validation

The `exists` rule queries a model's table on the model's connection, so it checks sushi rows:

```rust,ignore
#[derive(Deserialize, Validate)]
struct Assignment {
    #[validate(exists(Role::id))]
    role: i64,
}
```

The table-name form, `exists("roles", "id")`, queries the default connection and doesn't see them.

### Custom schema

Sushi infers each column's type from its first value that isn't null: an integer is an `integer`
column, a float a `float`, a string a `string`, a `bool` a `boolean`, a `Timestamp` a `date_time`, and
a JSON array or object a `json` column. Every column is nullable. When the inference doesn't fit,
declare the types in `get_schema`, PHP's `$schema`:

```rust,ignore
impl Sushi for Product {
    fn rows() -> Option<Vec<Row>> {
        Some(vec![
            row! { "name" => "Lawn Mower", "price" => "226.99" },
            row! { "name" => "Leaf Blower", "price" => "134.99" },
        ])
    }

    fn get_schema() -> Schema {
        Schema::new().column("price", Type::Float)
    }
}
```

`after_migrate`, PHP's `afterMigrate(Blueprint $table)`, changes the table before it's created, for
an index or an extra column:

```rust,ignore
fn after_migrate(table: &mut Blueprint) {
    table.index("name");
}
```

### Rows read at runtime

Implement `get_rows` instead of `rows` to read the rows when the model boots, from a file or an API.
`Row::from_json`, `Row::from_serialize`, and `rows_from_json` turn JSON objects and `Serialize`
structs into rows:

```rust,ignore
impl Sushi for Role {
    async fn get_rows() -> laravel::Result<Vec<Row>> {
        let roles: Vec<RoleRecord> = read_roles_csv("resources/roles.csv")?;
        roles.iter().map(Row::from_serialize).collect()
    }
}
```

When the rows may be empty, as an API that returns nothing, declare every column in `get_schema`
so that sushi can still create the table.

### Caching

Sushi caches the database of a model that has `rows` in an SQLite file,
`storage/framework/cache/sushi-<connection>-<key>.sqlite` (the connection's name in kebab case,
then a hash of its exact name and of the model, so `sushi.user_roles` and `sushi.userRoles` never
share a file). It
rebuilds the file when the running executable is newer than the file, which a rebuild of the
program makes it; PHP compares with the model's source file instead. When the cache directory
doesn't exist or isn't writable, the model uses an in-memory database.

Models that implement `get_rows` aren't cached, unless `sushi_should_cache` says so. To rebuild the
cache when a data file changes rather than the program, return that file from
`sushi_cache_reference_path`:

```rust,ignore
impl Sushi for Role {
    async fn get_rows() -> laravel::Result<Vec<Row>> { /* read resources/roles.csv */ }

    fn sushi_should_cache() -> bool {
        true
    }

    fn sushi_cache_reference_path() -> Option<PathBuf> {
        Some(PathBuf::from("resources/roles.csv"))
    }
}
```

`laravel_sushi_rs::refresh::<Role>()` boots a model again, reading its rows again or rebuilding a
stale cache. `storage`, `cache_path` and `connection` report where a booted model's database is.

| Variable | Setting | Default |
| --- | --- | --- |
| `SUSHI_CACHE_PATH` | The directory of the cache files, PHP's `sushi.cache-path` | `storage/framework/cache` |
| `SUSHI_CACHE_PREFIX` | The first part of the files' names, PHP's `sushi.cache-prefix` | `sushi` |

The `SushiServiceProvider` reads these variables. An application that boots its models without the
provider keeps the defaults, unless it registers `SushiConfig` itself (`config.set(..)` in
`with_config`).

### Keys

A model whose rows have no key gets an auto-incrementing integer key, numbered in row order. Rows
with integer keys keep theirs, and the column auto-increments. A model with a `String`, `Uuid` or
`Ulid` key keeps the keys of its rows (PHP's `$incrementing = false` and `$keyType`). A `Uuid` or
`Ulid` key, or a `Newtype` over one, is stored as laravel-rust binds it, in lowercase, so a row may give
`"01ARZ3NDEKTSV4RRFFQ69G5FAV"` and `find` still matches it on SQLite, which compares text by case.
Declare a column `Type::Uuid` or `Type::Ulid` in the schema, such as a key of a regular model, to
store its values the same way. A value that isn't a UUID or a ULID is stored as given.

`sushi_insert_chunk_size`, PHP's `$sushiInsertChunkSize`, sets how many rows each insert carries (100
by default); lower it if an insert hits SQLite's limit of bound variables.

## How it works

Booting a model registers its connection with `DatabaseManager::add_connection`, on one of:

- an in-memory database, with a single connection that the pool never closes for its age. The
  database is built apart first, so rows that fail to load or to insert register nothing and a
  refresh that fails keeps the old rows. The registered connection then creates and fills the table
  each time it opens (see [Lost connections](#lost-connections));
- the cache file, when it's at least as new as the reference path;
- a new cache file, built next to the cache under a name of its own and moved over it once complete,
  with the reference path's modification time, so a concurrent boot never reads it half-built. A
  lock on `<cache>.lock` keeps a slower build from replacing a cache built from a newer reference.

Building creates the table with the schema builder, from the model's key, the columns of the rows in
the order they first appear, the schema's other columns, the model's `created_at` and `updated_at`
when the rows lack them, and `after_migrate`; then inserts the rows in chunks with the query
builder.

### Lost connections

laravel-rust 0.5 pings a connection that was idle for over a second, and a query abandoned during the
ping, as when a client drops its request, closes the connection. `Connection::disconnect` closes it
too. An in-memory SQLite database is destroyed with its connection, so sushi has the next one create
the table again with the rows the model booted with, without calling `get_rows`. What the application
wrote to an in-memory sushi model since is lost; a cached model keeps it in its file.

laravel-rust 0.5 also repeats a query once when its connection drops while it runs. That never
happens to a sushi model's own queries, whose database is in the process. It does to the regular side
of a relation, on PostgreSQL or MySQL: a read returns the same rows, but a write whose reply was lost
can be applied twice, so use `db::transaction` for a write that must not repeat.

## Compared with sushi (PHP)

| Feature | PHP | This crate |
| --- | --- | --- |
| Rows in the code | `$rows` | `rows()` |
| Rows read at runtime | `getRows()` | `get_rows()` (async) |
| Declared column types | `$schema`, `getSchema()` | `get_schema()` → `Schema` |
| Table changes after the columns | `afterMigrate(Blueprint $table)` | `after_migrate(&mut Blueprint)` |
| Insert chunk size | `$sushiInsertChunkSize` | `sushi_insert_chunk_size()` |
| Caching on/off | `sushiShouldCache()`, on with `$rows` | `sushi_should_cache()`, on with `rows()` |
| Cache invalidation | `sushiCacheReferencePath()`, the model's PHP file | `sushi_cache_reference_path()`, the running executable |
| Cache settings | `sushi.cache-path`, `sushi.cache-prefix` | `SUSHI_CACHE_PATH`, `SUSHI_CACHE_PREFIX` (`SushiConfig`) |
| Cache file name | `sushi-<class in kebab case>.sqlite` | `sushi-<connection in kebab case>-<key>.sqlite` |
| In-memory database when the cache directory is missing or not writable | ✓ | ✓ |
| Concurrent builds of one cache file | builds in place, ignores "table already exists" | builds apart and moves over the cache |
| Connection | registered as `database.connections.<class>` | registered under the model's `#[model(connection)]` |
| Boot | on the model's first use (`bootSushi`) | when the application boots (`SushiServiceProvider`), or `boot::<M>()` before first use |
| Reset (tests) | `resetStatics()` | `refresh::<M>()` |
| Query builder, pagination, `find`, aggregates | ✓ | ✓ |
| Regular model → sushi model relations, lazy and eager | ✓ | ✓ |
| Sushi model → regular model relations | ✓ (`newRelatedInstance`) | ✓ when the regular model names its connection; else the query runs on the sushi connection (no laravel-rust hook) |
| Sushi model → sushi model relations | ✓ | ✓ |
| `whereHas` across the two databases | ✗ | ✗ (`has`, `has_where`, ...) |
| `exists` validation rule | `exists:App\Models\Role,id` | `exists(Role::id)` |
| Integer, float, string, `DateTime` inference | ✓ | ✓ |
| Numeric string (`"226.99"`) | `float` column | `string` column (declare `Type::Float` to convert) |
| `bool` | `string` column | `boolean` column |
| Array or object value | fails | `json` column |
| Columns | the first row's (others fail to insert) | every row's, typed by the first non-null value, plus the schema's other columns |
| Null first value | `string` column | the type of the next non-null value, or `string` |
| Timestamps | only with an explicit `$timestamps` | when the model has `created_at` / `updated_at` fields |
| String keys | `$incrementing = false`, `$keyType = 'string'` | a `String`, `Uuid` or `Ulid` key |
| UUID and ULID values | stored as given | `Uuid` / `Ulid` keys and `Type::Uuid` / `Type::Ulid` columns stored in lowercase, as laravel-rust binds them |
| Writes to a sushi model | go to its SQLite database | the same |

### What laravel-rust 0.5 lacks for a full port

- **A hook when a model's connection is first resolved** (Eloquent's `bootSushi` /
  `resolveConnection`). Without it, a sushi model can't build its database on first use; the
  provider or `boot::<M>()` builds it ahead.
- **A way for a model to keep its relations off its own connection** (Eloquent's
  `newRelatedInstance`). `model::__Connection::relate` moves every relation query onto the connection
  the parent was read from unless the related model names a connection, and the attribute that
  could opt out doesn't exist. Hence the `#[model(connection = "app")]` advice above.

## Development

`scripts/check` runs every check a change must pass: formatting, clippy with `-D warnings`, the unit
and integration tests (in-memory SQLite), doctests, docs, and `cargo publish --dry-run`. The
relations with regular models on PostgreSQL and MySQL, also when the server's connection drops, run
when `DATABASE_URL_PGSQL` and `DATABASE_URL_MYSQL` point at empty databases that the tests may drop
tables in:

```sh
DATABASE_URL_PGSQL=postgres://root@127.0.0.1:5433/rs_sushi \
DATABASE_URL_MYSQL=mysql://root@127.0.0.1:3306/rs_sushi \
    scripts/check
```

See [`AGENTS.md`](AGENTS.md) for the conventions.

## License

MIT, as the PHP package. See [`LICENSE`](LICENSE).
