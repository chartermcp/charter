//! Background job that delivers one rendered outbound message.
//!
//! Transport settings are installed once at process startup (see
//! [`install_transport`]); this job does not re-read the environment.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::services::mail::transport::{LogTransport, SmtpTransport, Transport, TransportError};
use crate::services::mail::{MailConfig, MailerKind, OutboundMessage};

/// Completed send keys for the lifetime of this worker process only (lost on
/// restart). A queue retry after SMTP accepted therefore skips a second send.
static SENT_IDEMPOTENCY_KEYS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Transport snapped at mailer construction; workers reuse it instead of env.
static INSTALLED_TRANSPORT: OnceLock<Arc<dyn Transport>> = OnceLock::new();

/// Record the process-wide mail transport (called when the mailer is built).
pub(crate) fn install_transport(transport: Arc<dyn Transport>) {
    drop(INSTALLED_TRANSPORT.set(transport));
}

/// Payload for `mail.send` jobs: a fully rendered message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailSendJob {
    pub message: OutboundMessage,
    /// Stable for the lifetime of this queued job; worker retries reuse it.
    pub idempotency_key: String,
}

impl database::jobs::Job for MailSendJob {
    const JOB_TYPE: &'static str = "mail.send";
    const QUEUE: &'static str = "mail";
    const MAX_ATTEMPTS: i32 = 5;

    async fn handle(self, _ctx: database::jobs::JobContext) -> Result<(), database::jobs::JobError> {
        {
            let guard = SENT_IDEMPOTENCY_KEYS
                .lock()
                .map_err(|_| database::jobs::JobError::msg("mail idempotency lock poisoned"))?;
            if guard.contains(&self.idempotency_key) {
                tracing::debug!(
                    idempotency_key = %self.idempotency_key,
                    "mail.send already completed in this process, skipping"
                );
                return Ok(());
            }
        }

        let transport =
            installed_transport().map_err(|err| database::jobs::JobError::msg(format!("mail transport: {err}")))?;
        transport
            .send(&self.message)
            .await
            .map_err(|err| database::jobs::JobError::msg(format!("mail send: {err}")))?;

        SENT_IDEMPOTENCY_KEYS
            .lock()
            .map_err(|_| database::jobs::JobError::msg("mail idempotency lock poisoned"))?
            .insert(self.idempotency_key);
        Ok(())
    }
}

fn installed_transport() -> Result<Arc<dyn Transport>, TransportError> {
    if let Some(transport) = INSTALLED_TRANSPORT.get() {
        return Ok(Arc::clone(transport));
    }
    // Standalone `charter work` without a prior mailer: fall back once.
    let config = MailConfig::from_env().map_err(|err| TransportError::Message(err.to_string()))?;
    let transport = build_transport(&config)?;
    drop(INSTALLED_TRANSPORT.set(Arc::clone(&transport)));
    Ok(transport)
}

/// Build the transport selected by `config`.
pub(crate) fn build_transport(config: &MailConfig) -> Result<Arc<dyn Transport>, TransportError> {
    match config.mailer {
        MailerKind::Log => Ok(Arc::new(LogTransport)),
        MailerKind::Smtp => {
            let smtp = config
                .smtp
                .as_ref()
                .ok_or_else(|| TransportError::Message("smtp mailer missing smtp settings".to_owned()))?;
            Ok(Arc::new(SmtpTransport::from_config(smtp)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::mail::{Address, Body, Envelope};

    #[test]
    fn mail_send_job_deserializes_idempotency_key() {
        let json = r#"{
            "message": {
                "from": { "email": "a@example.com" },
                "envelope": {
                    "to": [{ "email": "b@example.com" }],
                    "subject": "hi"
                },
                "body": { "text": "hello" }
            },
            "idempotency_key": "key-1"
        }"#;
        let job: MailSendJob = serde_json::from_str(json).unwrap();
        assert_eq!(job.idempotency_key, "key-1");
        assert_eq!(job.message.envelope.subject, "hi");
    }

    #[test]
    fn mail_send_job_roundtrip_preserves_idempotency_key() {
        let job = MailSendJob {
            message: OutboundMessage {
                from: Address::new("noreply@example.com"),
                envelope: Envelope {
                    to: vec![Address::new("user@example.com")],
                    subject: "test".to_owned(),
                    reply_to: None,
                },
                body: Body {
                    text: Some("body".to_owned()),
                    html: None,
                },
            },
            idempotency_key: "abc-def".to_owned(),
        };
        let raw = serde_json::to_string(&job).unwrap();
        let back: MailSendJob = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.idempotency_key, job.idempotency_key);
    }
}
