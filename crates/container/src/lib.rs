#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]
//! A service container for Axum applications.
//!
//! [`Container`] is a `TypeId`-keyed map of singleton services shared behind an
//! [`Arc`]. The lifecycle is **build-then-freeze**: the container is mutated
//! (`&mut self`) only while [`ServiceProvider`]s register services at boot, then
//! wrapped in an `Arc` and shared read-only for the lifetime of the process — so
//! it needs no `RwLock`/`Mutex`, because requests only ever *read* the map.
//!
//! Two kinds of service can be stored:
//!
//! - **Concrete types** via [`register`](Container::register) /
//!   [`resolve`](Container::resolve).
//! - **Trait objects ("ports")** via [`bind`](Container::bind) /
//!   [`resolve_dyn`](Container::resolve_dyn) — e.g. an `Arc<dyn Database>` that
//!   the rest of the app depends on without knowing the concrete backend.
//!
//! Resolution is *runtime*-checked: a missing or mistyped service panics. Pair
//! the panicking accessors with a boot-time smoke check (resolve everything once
//! before serving), or use the non-panicking [`try_resolve`](Container::try_resolve)
//! / [`try_resolve_dyn`](Container::try_resolve_dyn) variants.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//! use container::{Container, ServiceProvider};
//!
//! // A service the app depends on, and a concrete backend for it.
//! trait Store: Send + Sync {
//!     fn query(&self) -> String;
//! }
//!
//! struct Postgres;
//! impl Store for Postgres {
//!     fn query(&self) -> String {
//!         "rows".to_owned()
//!     }
//! }
//!
//! struct Repository {
//!     store: Arc<dyn Store>,
//! }
//!
//! struct StoreProvider;
//! impl ServiceProvider for StoreProvider {
//!     fn register(&self, c: &mut Container) {
//!         c.bind::<dyn Store>(Arc::new(Postgres));
//!     }
//! }
//!
//! struct RepositoryProvider;
//! impl ServiceProvider for RepositoryProvider {
//!     fn register(&self, c: &mut Container) {
//!         // Order matters: this runs after `StoreProvider`.
//!         let store = c.resolve_dyn::<dyn Store>();
//!         c.register(Repository { store });
//!     }
//! }
//!
//! let mut c = Container::new();
//! for provider in [
//!     &StoreProvider as &dyn ServiceProvider,
//!     &RepositoryProvider,
//! ] {
//!     provider.register(&mut c);
//! }
//!
//! let repo = c.resolve::<Repository>();
//! assert_eq!(repo.store.query(), "rows");
//! ```

use std::any::{Any, TypeId, type_name};
use std::collections::HashMap;
use std::sync::Arc;

/// A type-erased, thread-safe singleton handle as stored in the container.
type AnyService = Arc<dyn Any + Send + Sync>;

/// A registry of singleton services, keyed by type.
///
/// See the [crate-level docs](crate) for the build-then-freeze lifecycle and the
/// concrete-vs-port distinction.
#[derive(Default)]
pub struct Container {
    services: HashMap<TypeId, AnyService>,
}

#[deprecated]
impl Container {
    /// Create an empty container.
    #[must_use = "container is empty by default"]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of registered services.
    #[must_use]
    pub fn len(&self) -> usize {
        self.services.len()
    }

    /// Whether no services have been registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
    }

    /// Whether a service is registered under type `T`.
    ///
    /// Works for both concrete types (registered via [`register`](Self::register))
    /// and trait objects (bound via [`bind`](Self::bind)), since each is keyed by
    /// its own [`TypeId`].
    #[must_use]
    pub fn contains<T>(&self) -> bool
    where
        T: ?Sized + 'static,
    {
        self.services.contains_key(&TypeId::of::<T>())
    }

    // ---- Concrete services -------------------------------------------------

    /// Register a concrete singleton, keyed by its concrete type.
    ///
    /// In debug builds, registering the same type twice trips a
    /// [`debug_assert!`] to surface accidental clobbering; in release builds the
    /// later registration silently wins.
    pub fn register<T>(&mut self, service: T)
    where
        T: Send + Sync + 'static,
    {
        let prev = self.services.insert(TypeId::of::<T>(), Arc::new(service));
        debug_assert!(
            prev.is_none(),
            "service `{}` registered twice",
            type_name::<T>(),
        );
    }

    /// Resolve a concrete service registered with [`register`](Self::register).
    ///
    /// # Panics
    ///
    /// Panics if no service is registered under `T`. Prefer
    /// [`try_resolve`](Self::try_resolve) when absence is expected, or run a
    /// boot-time smoke check so this fails at startup rather than per-request.
    #[must_use]
    #[allow(clippy::panic)]
    pub fn resolve<T>(&self) -> Arc<T>
    where
        T: Send + Sync + 'static,
    {
        self.try_resolve::<T>()
            .unwrap_or_else(|| panic!("service `{}` not registered", type_name::<T>()))
    }

    /// Resolve a concrete service, returning [`None`] if it was never registered.
    #[must_use]
    pub fn try_resolve<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        let stored = Arc::clone(self.services.get(&TypeId::of::<T>())?);
        stored.downcast::<T>().ok()
    }

    // ---- Trait objects (ports) ---------------------------------------------
    //
    // A `dyn Trait` cannot be recovered via `Any::downcast`, so a port is stored
    // as a double `Arc` (`Arc<Arc<dyn Trait>>`). `TypeId::of` accepts
    // `?Sized + 'static`, so the trait itself is a valid key. The extra `Arc` is
    // negligible at singleton scale and is why ports use distinct methods.

    /// Bind a trait object so it can be resolved by its *trait* type, e.g.
    /// `container.bind::<dyn Store>(Arc::new(Postgres::new()))`.
    ///
    /// As with [`register`](Self::register), a duplicate binding trips a
    /// [`debug_assert!`] in debug builds.
    pub fn bind<T>(&mut self, service: Arc<T>)
    where
        T: ?Sized + Send + Sync + 'static,
    {
        let prev = self.services.insert(TypeId::of::<T>(), Arc::new(service));
        debug_assert!(prev.is_none(), "port `{}` bound twice", type_name::<T>());
    }

    /// Resolve a trait object bound with [`bind`](Self::bind).
    ///
    /// # Panics
    ///
    /// Panics if no port is bound under `T`. Prefer
    /// [`try_resolve_dyn`](Self::try_resolve_dyn) when absence is expected.
    #[must_use]
    #[allow(clippy::panic)]
    pub fn resolve_dyn<T>(&self) -> Arc<T>
    where
        T: ?Sized + Send + Sync + 'static,
    {
        self.try_resolve_dyn::<T>()
            .unwrap_or_else(|| panic!("port `{}` not bound", type_name::<T>()))
    }

    /// Resolve a bound port, returning [`None`] if it was never bound.
    #[must_use]
    pub fn try_resolve_dyn<T>(&self) -> Option<Arc<T>>
    where
        T: ?Sized + Send + Sync + 'static,
    {
        let stored = Arc::clone(self.services.get(&TypeId::of::<T>())?);
        let nested = stored.downcast::<Arc<T>>().ok()?;
        Some(Arc::clone(nested.as_ref()))
    }
}

/// A registration module that wires related services into a [`Container`].
///
/// Implementations resolve their dependencies (which must have been registered
/// by an earlier provider) and register what they construct. Providers take
/// `&self`, so they may carry configuration if needed.
///
/// # Example
///
/// ```
/// use container::{Container, ServiceProvider};
///
/// struct Config {
///     name: String,
/// }
///
/// struct GreeterProvider {
///     config: Config,
/// }
///
/// impl ServiceProvider for GreeterProvider {
///     fn register(&self, c: &mut Container) {
///         c.register(self.config.name.clone());
///     }
/// }
/// ```
pub trait ServiceProvider {
    /// Register this module's services into `container`.
    fn register(&self, container: &mut Container);
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Store: Send + Sync {
        fn query(&self) -> String;
    }

    struct Postgres {
        name: &'static str,
    }

    impl Store for Postgres {
        fn query(&self) -> String {
            format!("query: {}", self.name)
        }
    }

    #[test]
    fn registers_and_resolves_concrete() {
        let mut c = Container::new();
        assert!(c.is_empty());

        c.register(42_u32);

        assert_eq!(c.len(), 1);
        assert!(c.contains::<u32>());
        assert_eq!(*c.resolve::<u32>(), 42);
    }

    #[test]
    fn binds_and_resolves_port() {
        let mut c = Container::new();
        c.bind::<dyn Store>(Arc::new(Postgres { name: "primary" }));

        assert!(c.contains::<dyn Store>());
        let store = c.resolve_dyn::<dyn Store>();
        assert_eq!(store.query(), "query: primary");
    }

    #[test]
    fn try_resolve_returns_none_when_absent() {
        let c = Container::new();
        assert!(c.try_resolve::<u32>().is_none());
        assert!(c.try_resolve_dyn::<dyn Store>().is_none());
    }

    #[test]
    fn concrete_and_port_keys_do_not_collide() {
        let mut c = Container::new();
        c.register(Postgres { name: "concrete" });
        c.bind::<dyn Store>(Arc::new(Postgres { name: "port" }));

        assert_eq!(c.resolve::<Postgres>().query(), "query: concrete");
        assert_eq!(c.resolve_dyn::<dyn Store>().query(), "query: port");
    }

    #[test]
    fn singletons_share_one_instance() {
        let mut c = Container::new();
        c.register(Arc::new(7_i64));

        let a = c.resolve::<Arc<i64>>();
        let b = c.resolve::<Arc<i64>>();
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn provider_wires_dependencies() {
        struct StoreProvider;
        impl ServiceProvider for StoreProvider {
            fn register(&self, c: &mut Container) {
                c.bind::<dyn Store>(Arc::new(Postgres { name: "wired" }));
            }
        }

        let mut c = Container::new();
        StoreProvider.register(&mut c);

        assert_eq!(c.resolve_dyn::<dyn Store>().query(), "query: wired");
    }
}
