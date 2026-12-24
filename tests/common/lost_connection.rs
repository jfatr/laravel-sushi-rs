//! laravel-rust 0.5 repeats a query once when its connection drops. This drops it at the worst
//! moment, when the server has run the statement and its reply is lost, in the relations between
//! sushi models and regular models on that server.
//!
//! The applications here don't use `refresh_database`: it runs each test in a transaction, where the
//! framework repeats nothing, and never pings a connection.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use laravel::config::database::ConnectionConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// An application that keeps its connections as an application in production does, and boots its
/// sushi models itself.
pub fn unrefreshed() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "app")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_env(
            "SUSHI_CACHE_PATH",
            cache_directory().to_string_lossy().as_ref(),
        )
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(SushiServiceProvider::new());
        })
        .create()
}

/// A proxy in front of the database server that can lose a reply.
#[derive(Clone, Default)]
struct Proxy(Arc<Mutex<Fault>>);

#[derive(Default)]
struct Fault {
    /// A part of the statement whose reply is lost, until it's prepared.
    statement: Option<&'static str>,
    lost: usize,
}

impl Proxy {
    fn fault(&self) -> MutexGuard<'_, Fault> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lose the reply to the next execution of a statement that contains `statement`.
    fn lose_reply_to(&self, statement: &'static str) -> laravel::Result<()> {
        // A new connection has no prepared statements, so the statement's text goes by again.
        db::connection("app")?.disconnect();
        *self.fault() = Fault {
            statement: Some(statement),
            lost: 0,
        };
        Ok(())
    }

    /// Whether `sent` prepares the statement to fail. That disarms the fault, so the statement's
    /// second run, on a new connection, goes through.
    fn prepares(&self, sent: &[u8]) -> bool {
        let mut fault = self.fault();
        let found = fault.statement.is_some_and(|statement| {
            sent.windows(statement.len())
                .any(|window| window == statement.as_bytes())
        });
        if found {
            fault.statement = None;
        }
        found
    }

    async fn serve(self, mut client: TcpStream, server: String) -> std::io::Result<()> {
        let mut server = TcpStream::connect(server).await?;
        let (mut from_client, mut from_server) = (vec![0; 65536], vec![0; 65536]);
        // Both drivers prepare a statement in one round trip and execute it in the next.
        let mut prepared = false;
        loop {
            tokio::select! {
                read = client.read(&mut from_client) => {
                    let sent = &from_client[..read?];
                    if sent.is_empty() {
                        return Ok(());
                    }
                    server.write_all(sent).await?;
                    if prepared {
                        // The server replies once it has run the statement.
                        if server.read(&mut from_server).await? > 0 {
                            self.fault().lost += 1;
                        }
                        return Ok(());
                    }
                    prepared = self.prepares(sent);
                }
                read = server.read(&mut from_server) => {
                    let replied = &from_server[..read?];
                    if replied.is_empty() {
                        return Ok(());
                    }
                    client.write_all(replied).await?;
                }
            }
        }
    }
}

/// `url` pointed at `port` on this machine without TLS, which would hide the statements from the
/// proxy, and the server it named.
fn through(url: &str, port: u16) -> (String, String) {
    let (default_port, plain) = if url.starts_with("mysql") {
        (":3306", "ssl-mode=disabled")
    } else {
        (":5432", "sslmode=disable")
    };
    let start = url.find("://").expect("a URL") + 3;
    let end = url[start..].find('/').map_or(url.len(), |at| start + at);
    let host = url[start..end]
        .rfind('@')
        .map_or(start, |at| start + at + 1);
    let mut server = url[host..end].to_owned();
    if !server.contains(':') {
        server.push_str(default_port);
    }
    let path = url[end..].split('?').next().unwrap_or_default();
    (
        format!("{}127.0.0.1:{port}{path}?{plain}", &url[..host]),
        server,
    )
}

/// Points the connection `app` at the server at `url`, through the proxy, with the regular models'
/// tables and rows.
async fn proxied(url: &str) -> laravel::Result<Proxy> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (url, server) = through(url, listener.local_addr()?.port());
    let proxy = Proxy::default();
    let serving = proxy.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(serving.clone().serve(client, server.clone()));
        }
    });

    db::manager().add_connection("app", ConnectionConfig::new(url));
    drop_tables().await?;
    db::migrate().await?;
    seed().await?;
    Ok(proxy)
}

async fn drop_tables() -> laravel::Result<()> {
    for table in ["users", "dishes", "makis", "migrations"] {
        db::connection("app")?
            .schema()
            .drop_if_exists(table)
            .await?;
    }
    Ok(())
}

/// The relations between sushi models and regular ones on the server at `url` load the same rows
/// when the server's connection drops, and the sushi models keep theirs.
pub async fn relations_survive(url: &str) -> laravel::Result<()> {
    laravel_sushi_rs::boot::<Role>().await?;
    laravel_sushi_rs::boot::<Ingredient>().await?;
    let proxy = proxied(url).await?;

    // From the sushi side: the relation's query is the one that's lost.
    proxy.lose_reply_to("users")?;
    let roles = Role::query()
        .with(Role::users)
        .order_by(Role::id)
        .get()
        .await?;
    assert_eq!(proxy.fault().lost, 1);
    let names: Vec<Vec<&str>> = roles
        .iter()
        .map(|role| role.users.iter().map(|user| user.name.as_str()).collect())
        .collect();
    assert_eq!(names, [vec!["Ann", "Cid"], vec!["Bob"], vec![]]);

    proxy.lose_reply_to("makis")?;
    let salmon = Ingredient::find_or_fail(1).await?;
    assert_eq!(salmon.maki().first().await?.unwrap().kind, "California");
    assert_eq!(proxy.fault().lost, 1);

    // From the regular side: the parents' query is lost, and the sushi rows are read afterwards.
    proxy.lose_reply_to("users")?;
    let users = User::query()
        .with(User::role)
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(proxy.fault().lost, 1);
    let labels: Vec<Option<&str>> = users
        .iter()
        .map(|user| user.role.as_ref().map(|role| role.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        [Some("Admin"), Some("Manager"), Some("Admin"), None]
    );

    // Associating is a write that the framework repeats too.
    proxy.lose_reply_to("update")?;
    User::query()
        .filter(User::id.eq(4))
        .update()
        .role_id(Some("user".to_owned()))
        .await?;
    assert_eq!(proxy.fault().lost, 1);
    let role = Role::find_or_fail("user".to_owned()).await?;
    assert_eq!(role.users().count().await?, 1);
    assert_eq!(User::query().count().await?, 4);

    // In a transaction nothing is repeated: the relation fails, and the sushi models still answer.
    proxy.lose_reply_to("users")?;
    let in_transaction = db::connection("app")?
        .transaction(async |_| role.users().get().await)
        .await;
    assert_eq!(proxy.fault().lost, 1);
    assert!(in_transaction.is_err(), "repeated in a transaction");
    assert_eq!(Role::query().count().await?, 3);
    assert_eq!(Ingredient::query().count().await?, 3);
    drop_tables().await
}
