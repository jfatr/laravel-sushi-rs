//! The service provider that boots the application's sushi models, and the package's settings
//! (PHP's `config('sushi.cache-path')` and `config('sushi.cache-prefix')`).

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use laravel::config::{Config, Env, Section};
use laravel::container::Container;
use laravel::foundation::ServiceProvider;

use crate::Sushi;

/// The package's settings.
#[derive(Clone, Debug, Section)]
pub struct SushiConfig {
    /// The directory of the cache files, PHP's `sushi.cache-path`. Unset, it's the application's
    /// `storage/framework/cache`. When the directory doesn't exist or isn't writable, models
    /// that would be cached use an in-memory database instead.
    #[env("SUSHI_CACHE_PATH")]
    pub cache_path: Option<PathBuf>,
    /// The first part of each cache file's name, PHP's `sushi.cache-prefix`.
    #[env("SUSHI_CACHE_PREFIX", default = "sushi")]
    pub cache_prefix: String,
}

/// The settings sushi works with: the cache directory and the file names' prefix.
#[derive(Debug)]
pub(crate) struct Settings {
    pub(crate) directory: PathBuf,
    pub(crate) prefix: String,
}

impl Settings {
    /// The settings of the current application: its [`SushiConfig`], or the defaults when the
    /// application didn't register the [`SushiServiceProvider`]. The directory defaults to the
    /// application's `storage/framework/cache`.
    pub(crate) fn current() -> laravel::Result<Self> {
        application()?;
        let config = laravel::config();
        let section = config.get::<SushiConfig>();
        Ok(Self {
            directory: section
                .and_then(|section| section.cache_path.clone())
                .unwrap_or_else(|| config.app.storage_path("framework/cache")),
            prefix: section.map_or_else(
                || "sushi".to_owned(),
                |section| section.cache_prefix.clone(),
            ),
        })
    }
}

/// Fails outside a running application, where `laravel::config()` and `db::manager()` would panic.
pub(crate) fn application() -> laravel::Result<()> {
    if laravel::context::Context::current().is_some() {
        Ok(())
    } else {
        Err(laravel::Error::msg(
            "sushi needs a running laravel-rust application: call it from a request, a command, a \
             test, or `Application::scope`",
        ))
    }
}

type BootFuture = Pin<Box<dyn Future<Output = laravel::Result<()>> + Send>>;

/// A model's name, and the function that boots it.
type BootModel = (&'static str, fn() -> BootFuture);

/// Boots sushi models when the application boots, so that their databases exist before the
/// first request, and registers the package's [`SushiConfig`].
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel_sushi_rs::Sushi;
/// # #[model(connection = "sushi.states")] pub struct State { pub id: i64 }
/// # impl Sushi for State {}
/// use laravel::Application;
/// use laravel_sushi_rs::SushiServiceProvider;
///
/// Application::configure().with_providers(|providers| {
///     providers.add(SushiServiceProvider::new().model::<State>());
/// });
/// ```
#[derive(Default)]
pub struct SushiServiceProvider {
    models: Vec<BootModel>,
}

impl SushiServiceProvider {
    /// A provider that boots no model yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Boots `M` when the application boots.
    #[must_use]
    pub fn model<M: Sushi>(mut self) -> Self {
        self.models.push((M::META.name, || {
            Box::pin(async { crate::boot::<M>().await.map(drop) })
        }));
        self
    }
}

impl fmt::Debug for SushiServiceProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SushiServiceProvider")
            .field(
                "models",
                &self.models.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl ServiceProvider for SushiServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        for (name, boot) in &self.models {
            boot()
                .await
                .map_err(|error| error.context(format!("booting the sushi model `{name}`")))?;
        }
        Ok(())
    }
}
