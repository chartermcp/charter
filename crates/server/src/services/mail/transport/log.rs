//! Writes the message to tracing instead of the network.

use async_trait::async_trait;

use super::{Transport, TransportError};
use crate::services::mail::OutboundMessage;

/// Development transport: logs subject and recipients at info.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LogTransport;

#[async_trait]
impl Transport for LogTransport {
    async fn send(&self, message: &OutboundMessage) -> Result<(), TransportError> {
        let to: Vec<&str> = message
            .envelope
            .to
            .iter()
            .map(|a| a.email.as_str())
            .collect();
        tracing::info!(
            mail.to = ?to,
            mail.from = %message.from.email,
            mail.subject = %message.envelope.subject,
            mail.html_len = message.body.html.as_ref().map_or(0, String::len),
            mail.text_len = message.body.text.as_ref().map_or(0, String::len),
            "mail.log transport: message not sent"
        );
        tracing::debug!(
            mail.to = ?to,
            mail.from = %message.from.email,
            mail.subject = %message.envelope.subject,
            "mail.log transport: message not sent"
        );
        Ok(())
    }
}
