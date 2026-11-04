//! Outbound message shapes: addresses, envelope, and body.

use serde::{Deserialize, Serialize};

/// A mailbox address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub email: String,
    pub name: Option<String>,
}

impl Address {
    #[must_use]
    pub fn new(email: impl Into<String>) -> Self {
        Self {
            email: email.into(),
            name: None,
        }
    }

    #[must_use]
    pub fn with_name(email: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            email: email.into(),
            name: Some(name.into()),
        }
    }
}

/// Subject and recipients for one message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub to: Vec<Address>,
    pub subject: String,
    pub reply_to: Option<Address>,
}

/// HTML and/or plain-text body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body {
    pub html: Option<String>,
    pub text: Option<String>,
}

/// Fully rendered message ready for a [`super::transport::Transport`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundMessage {
    pub from: Address,
    pub envelope: Envelope,
    pub body: Body,
}
