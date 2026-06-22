//! [`container::ServiceProvider`] implementations that wire the application's
//! services into the [`crate::AppState`] container at boot. Each provider owns
//! the construction of one bounded set of services; [`AppState::new`] runs them
//! in dependency order.
//!
//! [`AppState::new`]: crate::AppState::new

pub(crate) mod database;
pub(crate) mod ledger;
pub(crate) mod pool;
pub(crate) mod queue;
pub(crate) mod services;
