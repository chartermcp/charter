//! Tracks whether the registry schema is initialized.
//!
//! Seeded at server startup by `snaapi serve` (which runs `ensure_schema()`
//! itself) and consulted by the `require_setup` middleware before any
//! metadata handler runs. The state is monotonic: it can only transition
//! from not-ready to ready, so a plain relaxed `AtomicBool` is sufficient.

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
