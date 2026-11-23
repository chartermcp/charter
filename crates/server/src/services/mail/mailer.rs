//! Mailer: render mailables and send or queue them.

use std::sync::Arc;

use kernel::jobs::{Queue, QueueExt};
use thiserror::Error;
use uuid::Uuid;

use super::config::MailConfig;
use super::message::{Body, Envelope, OutboundMessage};
use super::transport::Transport;
use crate::jobs::MailSendJob;

/// A typed email Charter can send.
pub trait Mailable: Send + Sync {
    fn envelope(&self) -> Envelope;
    fn body(&self) -> Body;
}

/// Failures rendering or delivering mail.
#[derive(Debug, Error)]
pub enum MailError {
    #[error("transport: {0}")]
    Transport(String),
    #[error("queue: {0}")]
    Queue(String),
}

/// Sends or queues rendered mail through a configured [`Transport`].
#[derive(Clone)]
pub struct Mailer {
    config: MailConfig,
    transport: Arc<dyn Transport>,
    queue: Arc<dyn Queue>,
}

impl Mailer {
    #[must_use]
    pub(crate) fn new(
        config: MailConfig,
        transport: Arc<dyn Transport>,
        queue: Arc<dyn Queue>,
    ) -> Self {
        Self {
            config,
            transport,
            queue,
        }
    }

    #[must_use]
    pub const fn config(&self) -> &MailConfig {
        &self.config
    }

    /// Render `mailable` and send it on the current task.
    pub async fn send(&self, mailable: &impl Mailable) -> Result<(), MailError> {
        let message = self.render(mailable);
        self.transport
            .send(&message)
            .await
            .map_err(|err| MailError::Transport(err.to_string()))?;
        Ok(())
    }

    /// Enqueue delivery via [`MailSendJob`].
    pub async fn queue(&self, mailable: &impl Mailable) -> Result<(), MailError> {
        let message = self.render(mailable);
        let job = MailSendJob {
            message,
            idempotency_key: Uuid::new_v4().to_string(),
        };
        self.queue
            .dispatch(job)
            .await
            .map_err(|err| MailError::Queue(err.to_string()))?;
        Ok(())
    }

    fn render(&self, mailable: &impl Mailable) -> OutboundMessage {
        OutboundMessage {
            from: self.config.default_from(),
            envelope: mailable.envelope(),
            body: mailable.body(),
        }
    }
}
