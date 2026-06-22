# Laravel/Symfony-style Service Container in Rust with Axum

This example implements:

-   `AppState` → service container
-   `ServiceProvider` → registration modules
-   Singleton services using `Arc`
-   Axum integration
-   Dependency resolution between services

## Why this shape

Two design choices are load-bearing and worth stating so they aren't "fixed" later:

-   **Build-then-freeze.** `AppState` is mutated (`&mut self`) only during the provider loop at
    boot, then wrapped in `Arc` and shared read-only. Registration never happens after startup, so
    the container needs **no** `RwLock`/`Mutex` — concurrent requests only ever *read* the map.
-   **`State<Arc<AppState>>`, never `State<AppState>`.** The whole container is shared behind one
    `Arc`; each request clones only that pointer. Do **not** add `#[derive(Clone)]` to `AppState`
    and pass it by value — that would clone the entire `HashMap` on every request.

## `main.rs`

``` rust
use axum::{
    extract::State,
    routing::get,
    Router,
};
use std::{
    any::{type_name, Any, TypeId},
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
};


// =======================
// Service Container
// =======================

#[derive(Default)]
struct AppState {
    services: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl AppState {
    fn new() -> Self {
        Self::default()
    }

    // ---- Concrete services -------------------------------------------------

    /// Register a concrete singleton, keyed by its concrete type.
    fn register<T>(&mut self, service: T)
    where
        T: Send + Sync + 'static,
    {
        // Catch double-registration / accidental clobbering in development.
        let prev = self
            .services
            .insert(TypeId::of::<T>(), Arc::new(service));
        debug_assert!(
            prev.is_none(),
            "service `{}` registered twice",
            type_name::<T>(),
        );
    }

    /// Resolve a concrete service registered with [`register`].
    fn resolve<T>(&self) -> Arc<T>
    where
        T: Send + Sync + 'static,
    {
        self.services
            .get(&TypeId::of::<T>())
            .unwrap_or_else(|| panic!("service `{}` not registered", type_name::<T>()))
            .clone()
            .downcast::<T>()
            .unwrap_or_else(|_| panic!("service `{}` registered under the wrong type", type_name::<T>()))
    }

    // ---- Trait objects (ports) ---------------------------------------------
    //
    // A `dyn Trait` cannot be recovered via `Any::downcast`, so a trait binding
    // stores a double `Arc` (`Arc<Arc<dyn Trait>>`). `TypeId::of` accepts
    // `?Sized + 'static`, so the trait itself is a valid key.

    /// Bind a trait object so it can be resolved by its *trait* type, e.g.
    /// `app.bind::<dyn Database>(Arc::new(Postgres::new()))`.
    fn bind<T>(&mut self, service: Arc<T>)
    where
        T: ?Sized + Send + Sync + 'static,
    {
        let prev = self
            .services
            .insert(TypeId::of::<T>(), Arc::new(service));
        debug_assert!(
            prev.is_none(),
            "port `{}` bound twice",
            type_name::<T>(),
        );
    }

    /// Resolve a trait object bound with [`bind`].
    fn resolve_dyn<T>(&self) -> Arc<T>
    where
        T: ?Sized + Send + Sync + 'static,
    {
        self.services
            .get(&TypeId::of::<T>())
            .unwrap_or_else(|| panic!("port `{}` not bound", type_name::<T>()))
            .clone()
            .downcast::<Arc<T>>()
            .unwrap_or_else(|_| panic!("port `{}` bound under the wrong type", type_name::<T>()))
            .as_ref()
            .clone()
    }
}


// =======================
// Service Provider
// =======================

trait ServiceProvider {
    fn register(&self, app: &mut AppState);
}


// =======================
// Services
// =======================

/// A *port*: the abstract capability the rest of the app depends on. Concrete
/// backends implement it, and consumers hold `Arc<dyn Store>` — not the struct.
trait Store: Send + Sync {
    fn query(&self) -> String;
}

struct Database {
    connection: String,
}

impl Database {
    fn new() -> Self {
        println!("Connecting to database...");

        Self {
            connection: "postgres://localhost/app".into(),
        }
    }
}

impl Store for Database {
    fn query(&self) -> String {
        format!(
            "Querying database: {}",
            self.connection
        )
    }
}


struct UserRepository {
    db: Arc<dyn Store>,
}

impl UserRepository {
    fn new(db: Arc<dyn Store>) -> Self {
        Self { db }
    }

    fn users(&self) -> String {
        format!(
            "Users: [{}]",
            self.db.query()
        )
    }
}


// =======================
// Providers
// =======================

struct DatabaseProvider;

impl ServiceProvider for DatabaseProvider {
    fn register(&self, app: &mut AppState) {
        // Bind the concrete `Database` *as* the `Store` port so consumers
        // depend on the trait, not the struct.
        app.bind::<dyn Store>(Arc::new(Database::new()));
    }
}


struct RepositoryProvider;

impl ServiceProvider for RepositoryProvider {
    fn register(&self, app: &mut AppState) {
        // NOTE: registration order matters — this provider must run *after*
        // `DatabaseProvider`, or `resolve_dyn` panics at boot.
        let db = app.resolve_dyn::<dyn Store>();

        let repo = UserRepository::new(db);

        app.register(repo);
    }
}


// =======================
// Axum Handlers
// =======================

async fn users(
    State(app): State<Arc<AppState>>,
) -> String {
    let users = app.resolve::<UserRepository>();

    users.users()
}


// =======================
// Application Bootstrap
// =======================

#[tokio::main]
async fn main() {
    let mut app = AppState::new();

    let providers: Vec<Box<dyn ServiceProvider>> = vec![
        Box::new(DatabaseProvider),
        Box::new(RepositoryProvider),
    ];

    for provider in providers {
        provider.register(&mut app);
    }

    // Boot-time smoke check: resolve everything handlers will need *now*, so a
    // wiring mistake fails at startup instead of on the first live request.
    let _ = app.resolve_dyn::<dyn Store>();
    let _ = app.resolve::<UserRepository>();

    let app = Arc::new(app);

    let router = Router::new()
        .route("/users", get(users))
        .with_state(app);

    let addr = SocketAddr::from(([127,0,0,1], 3000));

    println!("Listening on http://{}", addr);

    axum::serve(
        tokio::net::TcpListener::bind(addr)
            .await
            .unwrap(),
        router,
    )
    .await
    .unwrap();
}
```

## Install dependencies

``` bash
cargo add axum tokio
```

## Run

``` bash
cargo run
```

Test:

``` bash
curl http://localhost:3000/users
```

Output:

    Users: [Querying database: postgres://localhost/app]

## Architecture

    main()
     |
     ├── AppState::new()
     |
     ├── DatabaseProvider
     |      └── bind::<dyn Store>(Database)
     |
     ├── RepositoryProvider
     |      └── resolve_dyn::<dyn Store>()
     |      └── register(UserRepository)
     |
     ├── boot-time smoke check (resolve everything once)
     |
     └── Axum Request
            |
            └── resolve(UserRepository)

## Limitations / trade-offs

These are inherent to a `TypeId`-keyed map and worth knowing before leaning on it:

-   **Resolution is runtime-checked, not compile-time.** Nothing forces every `resolve` to have a
    matching `register`. A missing or mistyped service panics — at boot if you keep the smoke check
    above, otherwise on a live request. The `type_name` in the panic messages is what makes those
    failures diagnosable.
-   **Registration order is load-bearing.** A provider that resolves a dependency must run after the
    provider that registers it. There's no topological ordering; keep the `providers` vec ordered by
    dependency (infrastructure → repositories → services).
-   **Trait bindings cost one extra `Arc`.** `bind`/`resolve_dyn` store `Arc<Arc<dyn Trait>>` because
    a `dyn Trait` can't be `downcast`. Negligible at singleton scale, but it's why concrete and trait
    registration use separate methods.
-   **Silent clobbering is only caught in debug builds.** The `debug_assert!`s flag double-registration
    during development; in release they're compiled out and the later registration silently wins.

## Future improvements

Realistic next steps, with the Rust-specific caveats:

-   **`bind<Trait, Impl>()` — done.** Implemented above as `bind`/`resolve_dyn`.
-   **Async initialization.** Real backends connect asynchronously, but `ServiceProvider::register`
    is sync. Native `async fn` in traits is *not* dyn-compatible, so it breaks
    `Vec<Box<dyn ServiceProvider>>`. Either build async resources in `main` and hand the ready
    handles to sync providers, or make the trait `#[async_trait]` to keep boxed dynamic dispatch.
-   **Lazy service factories.** Store `Box<dyn Fn(&AppState) -> Arc<dyn Any + …>>` (or `OnceCell`)
    instead of eager values, so construction is deferred until first `resolve`.
-   **Configuration providers.** Give providers state (they already take `&self`) and pass a parsed
    config in, rather than the unit structs shown here.
-   **A compile-time-safe alternative.** When the dynamic map's runtime failures get painful, Axum's
    `FromRef` lets `AppState` hold *typed* fields and handlers extract `State<UserRepository>`
    directly — wiring is checked by the compiler, with the same handler ergonomics. The trade-off is
    less dynamic flexibility than the `TypeId` map.
-   **Automatic / scoped DI — be realistic.** Rust has no runtime reflection, so "automatic DI"
    means derive macros or a compile-time DI crate (e.g. `shaku`); manual wiring in providers is the
    simpler, recommended default. Per-request *scoped* lifetimes fight the `'static` + shared-`Arc`
    model and are genuinely hard — not a quick add.
