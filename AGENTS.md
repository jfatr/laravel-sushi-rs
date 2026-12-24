# Conventions for laravel-sushi-rs

This crate is a package for [laravel-rust](https://docs.rs/laravel-rust), a port of
[`calebporzio/sushi`](https://github.com/calebporzio/sushi). It follows the conventions
of Spatie's laravel-rust packages (`spatie-laravel-query-builder`, `spatie-laravel-permission`) and of
the framework itself. Review every change against these rules.

## Rust API

1. Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).
2. Every public type implements `Debug` (the `missing_debug_implementations` lint enforces it).
3. Every public item has documentation (`missing_docs`). A public function whose result fails documents
   its failures in an `# Errors` section (`clippy::missing_errors_doc`, part of `clippy::pedantic`).
4. Expected failures return `laravel::Error`, never panic. A panic is acceptable only for a broken
   invariant of this crate, with `unreachable!` and the reason.
5. No `unsafe` (`unsafe_code = "forbid"`).
6. Names follow the PHP package in snake case (`getRows` → `get_rows`, `sushiShouldCache` →
   `sushi_should_cache`). PHP's overridable properties and methods become `Sushi` trait methods
   with the PHP default.

## laravel-rust

7. Depend on `laravel-rust` with a caret requirement (`version = "0.5"`), never an exact pin (`=0.5.x`):
   an exact pin cannot be combined with applications on a newer patch.
8. Use the framework's public facade (`laravel::…`), never `laravel-rust-database` directly and never a
   `#[doc(hidden)]` item (`__name`).
9. Reuse what the framework owns: the connection is registered with `DatabaseManager::add_connection`,
   the table is created with the schema builder, and the rows are inserted with the query builder.
   Never write SQL the framework can compile.
10. When the framework lacks a hook the PHP package relies on (booting on first use,
    `newRelatedInstance`), don't work around it with internals: document the gap in the README's
    comparison table, with the API that's missing, and cover the current behaviour with a test.

## Behaviour

11. Behaviour follows the PHP package unless the README's comparison table says otherwise.
12. A cache file is never read half-built: it's built apart and moved over the cache once complete.
    An in-memory database is destroyed with its connection, so the registered connection fills each
    one it opens; never register one that would come back empty.

## Tests and docs

13. A bug fix comes with a regression test. Integration tests run a real laravel-rust application on
    in-memory SQLite (`tests/common`), with every sushi model cached in a directory of the test's own.
    `tests/servers.rs` runs the relations with the regular models on PostgreSQL and MySQL; its tests
    are `#[ignore]` and need a server (see the file's header).
14. A change to the public API updates the README examples and the comparison table with the PHP
    package.
15. `Cargo.lock` stays committed, including for this library, so CI and advisory checks are reproducible.
16. Nothing is pushed or published without the maintainer's say-so.
17. Relations between a sushi model and a regular one are where this port can break: every change to
    connections or relations runs `tests/relations.rs` and `tests/servers.rs`.
18. `scripts/check` must pass: formatting, clippy with `-D warnings`, tests, doctests, docs with
    `-D warnings`, and `cargo publish --dry-run`. Set `DATABASE_URL_PGSQL` and `DATABASE_URL_MYSQL` to
    run the server tests too.
