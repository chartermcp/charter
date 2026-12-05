# Architecture best practices

## Extract focused business operations

Extract a discrete business operation into a focused function or small struct when doing so makes the operation easier to reuse or test. Follow the project's module and naming conventions.

```rust
// services/order.rs
pub struct CreateOrder {
    inventory: Arc<dyn InventoryService>,
}

impl CreateOrder {
    pub fn new(inventory: Arc<dyn InventoryService>) -> Self {
        Self { inventory }
    }

    pub async fn handle(&self, data: CreateOrderData) -> Result<Order, Error> {
        let order = Order::create(data).await?;
        self.inventory.reserve(&order).await?;
        Ok(order)
    }
}
```

## Inject required dependencies

Prefer constructor injection (or explicit parameters) for dependencies required throughout an object's lifetime. Pass dependencies explicitly rather than reaching into global state.

Hidden dependency:

```rust
pub async fn store(Json(payload): Json<StoreOrder>) -> Result<Json<Order>, Error> {
    let service = OrderService::global(); // hidden global
    Ok(Json(service.create(payload).await?))
}
```

Injected dependency:

```rust
pub async fn store(
    State(service): State<Arc<OrderService>>,
    Json(payload): Json<StoreOrder>,
) -> Result<Json<Order>, Error> {
    Ok(Json(service.create(payload).await?))
}
```

## Depend on traits at boundaries

Depend on traits at system boundaries (payment gateways, notification channels, external services) when testability or interchangeable implementations justify the abstraction.

```rust
#[async_trait]
pub trait PaymentGateway: Send + Sync {
    async fn charge(&self, amount: i64, customer_id: &str) -> Result<PaymentResult, Error>;
}

pub struct OrderService {
    gateway: Arc<dyn PaymentGateway>,
}
```

Bind concrete implementations at the composition root (main or a bootstrap module).

## Specify a deterministic sort order

Without an explicit `ORDER BY`, row order is undefined. Choose an order that matches the feature, and add a unique tie-breaker when stable pagination matters.

```rust
// Unspecified order
let posts = sqlx::query_as::<_, Post>("SELECT * FROM posts").fetch_all(&pool).await?;

// Newest first with stable tie-breaker
let posts = sqlx::query_as::<_, Post>(
    "SELECT * FROM posts ORDER BY created_at DESC, id DESC"
)
.fetch_all(&pool)
.await?;
```

## Use atomic locks for race conditions

Use a lock when concurrent processes must run one at a time. Prefer database-level locks (`SELECT ... FOR UPDATE`) inside a transaction for data races, or an external lock service for cross-process coordination. Set lease times longer than the critical section can run.

```rust
// Database row lock inside a transaction
let mut tx = pool.begin().await?;
let product = sqlx::query_as::<_, Product>(
    "SELECT * FROM products WHERE id = $1 FOR UPDATE"
)
.bind(id)
.fetch_one(&mut *tx)
.await?;

// ... mutate product ...
tx.commit().await?;
```

## Prefer owned data at boundaries, borrow inside

Own data when crossing async or task boundaries. Borrow when the lifetime is clearly contained within a single function or scope. Avoid unnecessary `clone()`; prefer references or `Arc` when shared ownership is required.

## Use `tokio::spawn` or channels for post-response work

For work that does not need to block the response, spawn a task or send a message over a channel. Prefer a durable queue (or persistent job store) when the work needs retries or crash durability.

```rust
// Fire-and-forget in the current process
tokio::spawn(async move {
    let _ = log_page_view(page_id, user_id).await;
});
```

Use a persistent job queue when durability or retries matter.
