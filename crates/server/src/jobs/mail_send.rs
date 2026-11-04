//! Background job that delivers one rendered outbound message.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::services::mail::transport::{LogTransport, SmtpTransport, Transport, TransportError};
use crate::services::mail::{MailConfig, MailerKind, OutboundMessage};

/// Payload for `mail.send` jobs: a fully rendered message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailSendJob {
    pub message: OutboundMessage,
}

impl kernel::jobs::Job for MailSendJob {
    const JOB_TYPE: &'static str = "mail.send";
    const QUEUE: &'static str = "mail";
    const MAX_ATTEMPTS: i32 = 5;

    async fn handle(self, _ctx: kernel::jobs::JobContext) -> Result<(), kernel::jobs::JobError> {
        let transport = transport_from_env()
            .map_err(|err| kernel::jobs::JobError::msg(format!("mail transport: {err}")))?;
        transport
            .send(&self.message)
            .await
            .map_err(|err| kernel::jobs::JobError::msg(format!("mail send: {err}")))?;
        Ok(())
    }
}

fn transport_from_env() -> Result<Arc<dyn Transport>, TransportError> {
    let config = MailConfig::from_env().map_err(|err| TransportError::Message(err.to_string()))?;
    build_transport(&config)
}

/// Build the transport selected by `config`.
pub(crate) fn build_transport(config: &MailConfig) -> Result<Arc<dyn Transport>, TransportError> {
    match config.mailer {
        MailerKind::Log => Ok(Arc::new(LogTransport)),
        MailerKind::Smtp => {
            let smtp = config.smtp.as_ref().ok_or_else(|| {
                TransportError::Message("smtp mailer missing smtp settings".to_owned())
            })?;
            Ok(Arc::new(SmtpTransport::from_config(smtp)?))
        }
    }
}
