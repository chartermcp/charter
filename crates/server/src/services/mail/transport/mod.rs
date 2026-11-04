//! Mail transports: smtp and log.

mod log;
mod smtp;

use async_trait::async_trait;
use thiserror::Error;

pub(crate) use log::LogTransport;
pub(crate) use smtp::SmtpTransport;

use super::message::OutboundMessage;

/// Failure delivering one message.
#[derive(Debug, Error)]
pub(crate) enum TransportError {
    #[error("{0}")]
    Message(String),
}

/// Sends a rendered [`OutboundMessage`].
#[async_trait]
pub(crate) trait Transport: Send + Sync {
    async fn send(&self, message: &OutboundMessage) -> Result<(), TransportError>;
}
