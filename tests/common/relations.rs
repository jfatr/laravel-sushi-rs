//! Relations between sushi models and regular ones, shared by the SQLite and the server tests.

use super::*;

fn names(users: &[User]) -> Vec<&str> {
    users.iter().map(|user| user.name.as_str()).collect()
}

/// A regular model's relations to a sushi model: the related query names the sushi model's own
/// connection, so it runs there.
pub async fn regular_to_sushi() -> laravel::Result<()> {
    let ann = User::find_or_fail(1).await?;
    let role = ann.role().first().await?.unwrap();
    assert_eq!(role.label, "Admin");

    // Eager loading, and loading into models already read.
    let users = User::query()
        .with(User::role)
        .order_by(User::id)
        .get()
        .await?;
    let labels: Vec<Option<&str>> = users
        .iter()
        .map(|user| user.role.as_ref().map(|role| role.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        [Some("Admin"), Some("Manager"), Some("Admin"), None]
    );

    let mut bob = User::find_or_fail(2).await?;
    bob.load(User::role).await?;
    assert_eq!(bob.role.as_ref().unwrap().id, "manager");

    // Associating: the foreign key is a regular column.
    let user_role = laravel_sushi_rs_role("user").await?;
    User::query()
        .filter(User::id.eq(4))
        .update()
        .role_id(Some(user_role.id.clone()))
        .await?;
    let dee = User::query()
        .with(User::role)
        .filter(User::id.eq(4))
        .first()
        .await?;
    assert_eq!(dee.unwrap().role.as_ref().unwrap().label, "User");
    User::query()
        .filter(User::id.eq(4))
        .update()
        .role_id(None::<String>)
        .await?;

    // The PHP tests' `Maki` and `Ingredient`.
    let california = Maki::find_or_fail(1).await?;
    assert_eq!(california.ingredients().count().await?, 2);
    let makis = Maki::query()
        .with(Maki::ingredients)
        .order_by(Maki::id)
        .get()
        .await?;
    assert_eq!(makis[0].ingredients.len(), 2);
    assert_eq!(makis[1].ingredients[0].kind, "cucumber");

    // The default connection, unnamed, works the same way in this direction.
    let lunch = Dish::query()
        .with(Dish::ingredients)
        .filter(Dish::id.eq(1))
        .first()
        .await?;
    assert_eq!(lunch.unwrap().ingredients.len(), 2);
    Ok(())
}

async fn laravel_sushi_rs_role(id: &str) -> laravel::Result<Role> {
    Role::find_or_fail(id.to_owned()).await
}

/// A sushi model's relations to a regular model that names its connection.
pub async fn sushi_to_named_regular() -> laravel::Result<()> {
    let salmon = Ingredient::find_or_fail(1).await?;
    assert_eq!(salmon.maki().first().await?.unwrap().kind, "California");

    let ingredients = Ingredient::query()
        .with(Ingredient::maki)
        .order_by(Ingredient::id)
        .get()
        .await?;
    let makis: Vec<&str> = ingredients
        .iter()
        .map(|ingredient| ingredient.maki.kind.as_str())
        .collect();
    assert_eq!(makis, ["California", "California", "Philadelphia"]);

    let admin = Role::find_or_fail("admin".to_owned()).await?;
    let admins = admin.users().order_by(User::id).get().await?;
    assert_eq!(names(&admins), ["Ann", "Cid"]);

    let roles = Role::query()
        .with(Role::users)
        .with_count(Role::users)
        .order_by(Role::id)
        .get()
        .await?;
    let counts: Vec<u64> = roles.iter().map(|role| role.users.count()).collect();
    assert_eq!(counts, [2, 1, 0]);
    assert_eq!(names(&roles[0].users), ["Ann", "Cid"]);
    Ok(())
}

/// A sushi model's relations to another sushi model, each on its own connection.
pub async fn sushi_to_sushi() -> laravel::Result<()> {
    let permissions = Permission::query()
        .with(Permission::role)
        .order_by(Permission::id)
        .get()
        .await?;
    let labels: Vec<&str> = permissions
        .iter()
        .map(|permission| permission.role.label.as_str())
        .collect();
    assert_eq!(labels, ["Admin", "Admin", "Manager"]);

    let admin = Role::find_or_fail("admin".to_owned()).await?;
    assert_eq!(admin.permissions().count().await?, 2);
    Ok(())
}

/// A sushi model's relation to a regular model that doesn't name its connection runs on the sushi
/// model's connection, where the table doesn't exist. laravel-rust moves the queries of a model's
/// relations onto the connection the model was read from, unless the related model names one;
/// Eloquent's sushi overrides `newRelatedInstance` to avoid it, and laravel-rust has no such hook.
pub async fn sushi_to_unnamed_regular_runs_on_the_sushi_connection() -> laravel::Result<()> {
    let salmon = Ingredient::find_or_fail(1).await?;
    let error = salmon.dish().first().await.unwrap_err().to_string();
    assert!(error.contains("dishes"), "{error}");
    assert!(error.contains("sushi.ingredients"), "{error}");

    let error = Ingredient::query()
        .with(Ingredient::dish)
        .get()
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("sushi.ingredients"), "{error}");
    Ok(())
}

/// `has` and the other filters by related rows compile to one query that joins both tables, which
/// can't span two databases, as the PHP package's README warns for `whereHas`.
pub async fn filters_by_related_rows_fail_across_databases() -> laravel::Result<()> {
    assert!(User::query().has(User::role).get().await.is_err());
    assert!(Role::query().has(Role::users).get().await.is_err());
    Ok(())
}
