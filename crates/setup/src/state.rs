//! In-process cache of whether the instance has completed setup.
//!
//! Seeded at server startup (from a `Setup::is_installed` probe) and consulted
//! by the [`require_setup`](crate::require_setup) middleware before any gated
//! handler runs. A single `SetupState` is shared (cloned — it's `Arc`-backed)
//! across every router that gates on setup, so the install handler's one
//! `mark_ready()` opens them all at once. The state is monotonic — it only ever
//! transitions from not-ready to ready — so a relaxed `AtomicBool` suffices.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone)]
pub struct SetupState {
    ready: Arc<AtomicBool>,
}

impl SetupState {
    pub fn new(initially_ready: bool) -> Self {
        Self {
            ready: Arc::new(AtomicBool::new(initially_ready)),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::Relaxed);
    }
}
