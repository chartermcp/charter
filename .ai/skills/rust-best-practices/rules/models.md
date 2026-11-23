# Models and data structures

## Prefer owned data at boundaries, borrow inside

Own data when it crosses async boundaries, is stored, or is returned from public functions. Borrow when the lifetime is clearly contained within a single function.

```rust
// Public boundary — own the data
pub async fn get_user(id: i64) -> Result<User, Error> { ... }

// Internal — borrow when possible
fn display_name(user: &User) -> &str {
    &user.name
}
```

## Use structs for domain concepts

Model domain entities as structs. Prefer named fields over tuples for anything with more than one meaningful value.

```rust
#[derive(Debug, Clone)]
pub struct Order {
    pub id: i64,
    pub user_id: i64,
    pub total: i64,
    pub status: OrderStatus,
    pub created_at: DateTime<Utc>,
}
```

## Use enums for closed sets of values

Represent statuses, types, and other finite sets as enums rather than strings or integers. This makes invalid states unrepresentable.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "order_status", rename_all = "snake_case")]
pub enum OrderStatus {
    Pending,
    Paid,
    Shipped,
    Cancelled,
}
```

## Derive common traits deliberately

Derive `Debug`, `Clone`, and `PartialEq` when they are useful. Be cautious with `Copy` on types that contain heap data. Prefer explicit `From`/`TryFrom` implementations over loose conversions.

## Keep relationships explicit

Do not hide relationship loading inside getters that perform queries. Load related data at the call site or through a dedicated repository/query function so the query cost is visible.

## Prefer newtypes for domain primitives

Wrap primitive types (user IDs, money amounts, email addresses) in newtypes when it prevents mixing them up.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);
```
