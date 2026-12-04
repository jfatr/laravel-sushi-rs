use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("makis", |table| {
            table.id();
            table.string("kind");
        })
        .await?;
    tx.schema()
        .create("dishes", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            // The key of a sushi model, in another database: no foreign key constraint.
            table.string("role_id").nullable();
        })
        .await
}
