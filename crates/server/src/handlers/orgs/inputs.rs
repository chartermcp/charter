//! Request bodies for `/api/orgs/*`, extracted with [`crate::http::Valid`].

use kernel::db::OrgRole;
use kernel::validation::rules::{email as email_rule, required_str};
use kernel::validation::{Validate, ValidationErrors, Validator};
use serde::Deserialize;

/// Optional `role` on add-member / invite bodies after [`Validate`] has run.
pub(crate) fn optional_org_role(role: Option<&str>) -> OrgRole {
    role.map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(OrgRole::Member, |raw| {
            OrgRole::parse(raw).unwrap_or(OrgRole::Member)
        })
}

/// Required `role` on set-role bodies after [`Validate`] has run.
pub(crate) fn required_org_role(role: &str) -> OrgRole {
    OrgRole::parse(role.trim()).unwrap_or(OrgRole::Member)
}

#[derive(Debug, Deserialize)]
pub(crate) struct AddMemberBody {
    pub(crate) email: String,
    pub(crate) role: Option<String>,
}

impl Validate for AddMemberBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("email", &self.email.trim(), |e| email_rule(e));
        if let Some(raw) = self
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && OrgRole::parse(raw).is_none()
        {
            v.push(
                "role",
                "invalid_value",
                "role must be owner, admin, or member",
            );
        }
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct SetRoleBody {
    pub(crate) role: String,
}

impl Validate for SetRoleBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("role", &self.role.as_str(), |s| required_str(s));
        if OrgRole::parse(self.role.trim()).is_none() {
            v.push(
                "role",
                "invalid_value",
                "role must be owner, admin, or member",
            );
        }
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateInviteBody {
    pub(crate) email: String,
    pub(crate) role: Option<String>,
}

impl Validate for CreateInviteBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("email", &self.email.trim().to_ascii_lowercase(), |e| {
            email_rule(e)
        });
        if let Some(raw) = self
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match OrgRole::parse(raw) {
                None => {
                    v.push("role", "invalid_value", "role must be admin or member");
                }
                Some(OrgRole::Owner) => {
                    v.push("role", "invalid_value", "cannot invite as owner");
                }
                Some(_) => {}
            }
        }
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct AcceptBody {
    pub(crate) token: String,
    pub(crate) name: Option<String>,
    pub(crate) password: Option<String>,
}

impl Validate for AcceptBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("token", &self.token.trim(), |t| required_str(t));
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertSsoBody {
    pub(crate) issuer: String,
    #[serde(rename = "clientId")]
    pub(crate) client_id: String,
    #[serde(rename = "clientSecret")]
    pub(crate) client_secret: String,
    pub(crate) domains: Vec<String>,
    pub(crate) enabled: Option<bool>,
}

impl Validate for UpsertSsoBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("issuer", &self.issuer.trim(), |s| required_str(s))
            .check("clientId", &self.client_id.trim(), |s| required_str(s))
            .check("clientSecret", &self.client_secret.trim(), |s| {
                required_str(s)
            });
        if self.enabled.unwrap_or(false) {
            let non_empty = self.domains.iter().any(|d| !d.trim().is_empty());
            if !non_empty {
                v.push(
                    "domains",
                    "required",
                    "at least one email domain is required when sso is enabled",
                );
            }
        }
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateOrgBody {
    pub(crate) name: String,
    pub(crate) slug: Option<String>,
}

impl Validate for CreateOrgBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.trim(), |n| required_str(n));
        if let Some(slug) = self
            .slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && slug.contains(' ')
        {
            v.push("slug", "invalid_value", "slug cannot contain spaces");
        }
        v.finish()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpdateOrgBody {
    pub(crate) name: Option<String>,
    pub(crate) slug: Option<String>,
}

impl Validate for UpdateOrgBody {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        if let Some(name) = self.name.as_deref() {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                v.push("name", "invalid_value", "name cannot be empty");
            }
        }
        if let Some(slug) = self.slug.as_deref() {
            let trimmed = slug.trim();
            if trimmed.is_empty() {
                v.push("slug", "invalid_value", "slug cannot be empty");
            } else if trimmed.contains(' ') {
                v.push("slug", "invalid_value", "slug cannot contain spaces");
            }
        }
        v.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::validation::Validate;

    #[test]
    fn create_invite_rejects_owner_role() {
        let body = CreateInviteBody {
            email: "a@example.com".to_owned(),
            role: Some("owner".to_owned()),
        };
        let err = body.validate().unwrap_err();
        assert!(
            err.errors
                .iter()
                .any(|e| e.field == "role" && e.code == "invalid_value")
        );
    }

    #[test]
    fn create_org_requires_name() {
        let body = CreateOrgBody {
            name: "   ".to_owned(),
            slug: None,
        };
        let err = body.validate().unwrap_err();
        assert!(err.errors.iter().any(|e| e.field == "name"));
    }
}
