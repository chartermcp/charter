//! Invitation email for a Pro organization.

use crate::services::mail::{Address, Body, Envelope, Mailable};

/// Invite someone to join an organization.
#[derive(Debug, Clone)]
pub struct OrganizationInvite {
    pub to_email: String,
    pub org_name: String,
    pub org_role: String,
    pub accept_url: String,
    pub expires_at: String,
}

impl Mailable for OrganizationInvite {
    fn envelope(&self) -> Envelope {
        Envelope {
            to: vec![Address::new(self.to_email.clone())],
            subject: format!("You're invited to join {}", self.org_name),
            reply_to: None,
        }
    }

    fn body(&self) -> Body {
        let text = format!(
            "You have been invited to join {org} as {role}.\n\n\
             Accept the invitation:\n{url}\n\n\
             This link expires at {expires}.\n",
            org = self.org_name,
            role = self.org_role,
            url = self.accept_url,
            expires = self.expires_at,
        );
        let html = format!(
            "<p>You have been invited to join <strong>{org}</strong> as <strong>{role}</strong>.</p>\
             <p><a href=\"{url}\">Accept the invitation</a></p>\
             <p>This link expires at {expires}.</p>",
            org = escape(&self.org_name),
            role = escape(&self.org_role),
            url = escape(&self.accept_url),
            expires = escape(&self.expires_at),
        );
        Body {
            html: Some(html),
            text: Some(text),
        }
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
