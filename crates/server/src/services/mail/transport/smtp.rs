//! SMTP transport backed by lettre.

use async_trait::async_trait;
use lettre::message::{Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use super::{Transport, TransportError};
use crate::services::mail::{Address, OutboundMessage, SmtpConfig};

/// Delivers mail over SMTP (including SES SMTP endpoints).
#[derive(Clone)]
pub(crate) struct SmtpTransport {
    inner: AsyncSmtpTransport<Tokio1Executor>,
}

impl SmtpTransport {
    /// Build a transport from SMTP settings.
    ///
    /// # Errors
    /// Returns [`TransportError`] when the relay URL cannot be constructed.
    pub(crate) fn from_config(config: &SmtpConfig) -> Result<Self, TransportError> {
        let scheme = if config.implicit_tls { "smtps" } else { "smtp" };
        let url = format!("{scheme}://{}:{}", config.host, config.port);
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::from_url(&url)
            .map_err(|err| TransportError::Message(format!("smtp relay url: {err}")))?;
        if let (Some(user), Some(pass)) = (&config.username, &config.password) {
            builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
        }
        if let Some(domain) = &config.ehlo_domain {
            builder = builder.hello_name(ClientId::Domain(domain.clone()));
        }
        builder = builder.timeout(Some(config.timeout));
        Ok(Self {
            inner: builder.build(),
        })
    }
}

#[async_trait]
impl Transport for SmtpTransport {
    async fn send(&self, message: &OutboundMessage) -> Result<(), TransportError> {
        let email = build_lettre_message(message)?;
        self.inner
            .send(email)
            .await
            .map_err(|err| TransportError::Message(format!("smtp send: {err}")))?;
        Ok(())
    }
}

fn build_lettre_message(message: &OutboundMessage) -> Result<Message, TransportError> {
    let mut builder = Message::builder().from(mailbox(&message.from)?);
    for to in &message.envelope.to {
        builder = builder.to(mailbox(to)?);
    }
    if let Some(reply) = &message.envelope.reply_to {
        builder = builder.reply_to(mailbox(reply)?);
    }
    builder = builder.subject(&message.envelope.subject);

    let html = message.body.html.as_deref();
    let text = message.body.text.as_deref();
    let built = match (html, text) {
        (Some(html), Some(text)) => builder
            .multipart(MultiPart::alternative_plain_html(
                text.to_owned(),
                html.to_owned(),
            ))
            .map_err(|err| TransportError::Message(format!("build message: {err}")))?,
        (Some(html), None) => builder
            .singlepart(SinglePart::html(html.to_owned()))
            .map_err(|err| TransportError::Message(format!("build message: {err}")))?,
        (None, Some(text)) => builder
            .singlepart(SinglePart::plain(text.to_owned()))
            .map_err(|err| TransportError::Message(format!("build message: {err}")))?,
        (None, None) => {
            return Err(TransportError::Message(
                "message has neither html nor text body".to_owned(),
            ));
        }
    };
    Ok(built)
}

fn mailbox(address: &Address) -> Result<Mailbox, TransportError> {
    let email = address
        .email
        .parse()
        .map_err(|err| TransportError::Message(format!("bad address {}: {err}", address.email)))?;
    Ok(match &address.name {
        Some(name) => Mailbox::new(Some(name.clone()), email),
        None => Mailbox::new(None, email),
    })
}
