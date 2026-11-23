//! Outbound email: Laravel-shaped mailer with smtp and log transports.

mod config;
mod mailer;
mod message;
pub(crate) mod messages;
pub(crate) mod transport;

pub use config::{MailConfig, MailConfigError, MailerKind, SmtpConfig};
pub use mailer::{MailError, Mailable, Mailer};
pub use message::{Address, Body, Envelope, OutboundMessage};
pub use messages::OrganizationInvite;

use std::sync::Arc;

use kernel::jobs::Queue;

use crate::jobs::mail_send::build_transport;

/// Build a [`Mailer`] from the environment and `queue`.
///
/// # Errors
/// Propagates [`MailConfigError`] or transport construction failures.
pub(crate) fn mailer_from_env(
    queue: Arc<dyn Queue>,
) -> Result<Mailer, Box<dyn std::error::Error + Send + Sync>> {
    let config = MailConfig::from_env()?;
    let transport = build_transport(&config)?;
    crate::jobs::mail_send::install_transport(Arc::clone(&transport));
    Ok(Mailer::new(config, transport, queue))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::mail::transport::LogTransport;
    use kernel::jobs::Queue;

    struct MemoryQueue;

    #[async_trait::async_trait]
    impl Queue for MemoryQueue {
        async fn enqueue(
            &self,
            _spec: kernel::jobs::EnqueueSpec,
        ) -> kernel::jobs::Result<uuid::Uuid> {
            Ok(uuid::Uuid::nil())
        }

        async fn enqueue_batch(
            &self,
            _spec: kernel::jobs::BatchSpec,
        ) -> kernel::jobs::Result<kernel::jobs::DispatchedBatch> {
            Ok(kernel::jobs::DispatchedBatch {
                batch_id: uuid::Uuid::nil(),
                job_ids: vec![],
            })
        }
    }

    #[tokio::test]
    async fn log_transport_sends_invite() {
        let mailer = Mailer::new(
            MailConfig {
                mailer: MailerKind::Log,
                from: Some(Address::with_name("noreply@example.com", "Charter")),
                smtp: None,
            },
            Arc::new(LogTransport),
            Arc::new(MemoryQueue),
        );
        let invite = OrganizationInvite {
            to_email: "jane@example.com".to_owned(),
            org_name: "Acme".to_owned(),
            org_role: "member".to_owned(),
            accept_url: "https://example.com/accept?t=abc".to_owned(),
            expires_at: "2026-12-01T00:00:00Z".to_owned(),
        };
        mailer.send(&invite).await.unwrap();
        let envelope = invite.envelope();
        let body = invite.body();
        assert_eq!(envelope.to[0].email, "jane@example.com");
        assert!(envelope.subject.contains("Acme"));
        assert!(
            body.text
                .as_ref()
                .is_some_and(|t| t.contains("accept?t=abc"))
        );
    }
}
