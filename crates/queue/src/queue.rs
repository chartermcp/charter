//! The backend-agnostic [`Queue`] port plus the ergonomic [`QueueExt`] dispatch
//! surface.
//!
//! [`Queue`] is intentionally object-safe — its methods are non-generic and take
//! concrete `*Spec` arguments — so it can live behind `Arc<dyn Queue>` and be
//! swapped per backend (Postgres today via [`crate::PostgresQueue`], Cloudflare
//! /wasm later). The generic, Laravel-style `dispatch*` helpers that callers
//! actually reach for ride on [`QueueExt`], a blanket-implemented extension
//! trait: each serializes a [`Job`] into a spec and delegates to the object-safe
//! core, so they stay callable on a `dyn Queue`.

use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::job::Job;

/// Backend-appropriate marker for the [`Queue`] supertrait bound.
///
/// The native (sqlx) build hands an `Arc<dyn Queue>` to axum on a multi-threaded
/// runtime, which requires `Send + Sync`. The Cloudflare (wasm) build is
/// single-threaded with a `!Send` socket, so the bound is dropped there. Mirrors
/// `ledger`'s marker of the same name.
#[cfg(not(feature = "cloudflare"))]
pub trait MaybeSendSync: Send + Sync {}
#[cfg(not(feature = "cloudflare"))]
impl<T: Send + Sync + ?Sized> MaybeSendSync for T {}

#[cfg(feature = "cloudflare")]
pub trait MaybeSendSync {}
#[cfg(feature = "cloudflare")]
impl<T: ?Sized> MaybeSendSync for T {}

/// One already-serialized job, ready for a backend to persist. Backend-agnostic:
/// carries no `sqlx`/`db` types, so the [`Queue`] port stays wasm-safe.
#[derive(Debug, Clone)]
pub struct EnqueueSpec {
    pub queue: String,
    pub job_type: String,
    pub payload: Value,
    pub max_attempts: i32,
    /// Delay before the job becomes claimable; `Duration::ZERO` means "now".
    pub delay: Duration,
}

/// A set of [`EnqueueSpec`]s to persist together under one batch row.
#[derive(Debug, Clone)]
pub struct BatchSpec {
    pub name: String,
    pub options: Value,
    pub jobs: Vec<EnqueueSpec>,
}

/// Outcome of [`QueueExt::dispatch_batch`]. Holds the new batch id and every job
/// id that was enqueued, in dispatch order.
#[derive(Debug, Clone)]
pub struct DispatchedBatch {
    pub batch_id: Uuid,
    pub job_ids: Vec<Uuid>,
}

/// Object-safe enqueue port. Implemented per backend and stored as
/// `Arc<dyn Queue>`.
///
/// Callers normally reach for the generic [`QueueExt`] helpers rather than these
/// two methods directly.
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait Queue: MaybeSendSync {
    /// Persist one job and return its id.
    async fn enqueue(&self, spec: EnqueueSpec) -> Result<Uuid>;

    /// Persist a batch of jobs under one batch row, atomically, returning the
    /// batch id with every enqueued job id in dispatch order.
    async fn enqueue_batch(&self, spec: BatchSpec) -> Result<DispatchedBatch>;
}

/// Ergonomic, Laravel-style dispatch surface over any [`Queue`].
///
/// Blanket-implemented for every `Queue` (including `dyn Queue`), so these are
/// callable on `Arc<dyn Queue>` once `QueueExt` is in scope. Each method
/// serializes the [`Job`] into an [`EnqueueSpec`] and delegates to the
/// object-safe core.
#[cfg_attr(not(feature = "cloudflare"), async_trait::async_trait)]
#[cfg_attr(feature = "cloudflare", async_trait::async_trait(?Send))]
pub trait QueueExt: Queue {
    /// Run as soon as a worker is free.
    async fn dispatch<J: Job>(&self, job: J) -> Result<Uuid> {
        self.enqueue(spec_for::<J>(J::QUEUE, &job, Duration::ZERO)?)
            .await
    }

    /// Run on a specific queue name (overrides [`Job::QUEUE`]).
    async fn dispatch_on<J: Job>(&self, queue: &str, job: J) -> Result<Uuid> {
        self.enqueue(spec_for::<J>(queue, &job, Duration::ZERO)?)
            .await
    }

    /// Delay before the job becomes claimable.
    async fn dispatch_after<J: Job>(&self, job: J, delay: Duration) -> Result<Uuid> {
        self.enqueue(spec_for::<J>(J::QUEUE, &job, delay)?).await
    }

    /// Dispatch only when `condition` holds; otherwise a no-op returning
    /// [`Uuid::nil`].
    async fn dispatch_if<J: Job>(&self, condition: bool, job: J) -> Result<Uuid> {
        if condition {
            self.dispatch(job).await
        } else {
            Ok(Uuid::nil())
        }
    }

    /// Dispatch every job in `jobs` as one batch (see [`Queue::enqueue_batch`]).
    async fn dispatch_batch<J, I>(
        &self,
        name: &str,
        jobs: I,
        options: Value,
    ) -> Result<DispatchedBatch>
    where
        J: Job,
        I: IntoIterator<Item = J> + Send,
    {
        let jobs = jobs
            .into_iter()
            .map(|job| spec_for::<J>(J::QUEUE, &job, Duration::ZERO))
            .collect::<Result<Vec<_>>>()?;
        self.enqueue_batch(BatchSpec {
            name: name.to_owned(),
            options,
            jobs,
        })
        .await
    }
}

impl<T: Queue + ?Sized> QueueExt for T {}

/// Serialize `job` into an [`EnqueueSpec`] for `queue`, tagged with `J`'s type
/// discriminator and retry budget.
fn spec_for<J: Job>(queue: &str, job: &J, delay: Duration) -> Result<EnqueueSpec> {
    Ok(EnqueueSpec {
        queue: queue.to_owned(),
        job_type: J::JOB_TYPE.to_owned(),
        payload: serde_json::to_value(job).map_err(Error::Serialize)?,
        max_attempts: J::MAX_ATTEMPTS,
        delay,
    })
}
