//! Normalize the per-provider userinfo response into a common shape so the
//! callback handler only deals with one type.

use serde::Deserialize;
use serde_json::Value;

use super::provider::Provider;

#[derive(Debug, Clone)]
pub(super) struct OAuthProfile {
    /// Provider's stable account identifier — Google's `sub`, GitHub's `id`.
    /// Stored as a text column so we don't have to think about i64 vs string
    /// per provider.
    pub account_id: String,
    /// Provider-reported email. Required: we won't materialize a local user
    /// without one.
    pub email: String,
    /// Whether the provider says the email has been verified (Google
    /// `email_verified`, GitHub has no equivalent so we treat scope as proof).
    pub email_verified: bool,
    pub name: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum ProfileError {
    #[error("provider userinfo missing required field: {0}")]
    MissingField(&'static str),
    #[error("provider userinfo not parseable: {0}")]
    Parse(String),
}

impl OAuthProfile {
    pub(super) fn parse(provider: Provider, value: &Value) -> Result<Self, ProfileError> {
        match provider {
            Provider::Google => parse_google(value),
            Provider::Github => parse_github(value),
        }
    }
}

fn parse_google(v: &Value) -> Result<OAuthProfile, ProfileError> {
    #[derive(Deserialize)]
    struct GoogleUserinfo {
        sub: String,
        email: Option<String>,
        email_verified: Option<bool>,
        name: Option<String>,
        picture: Option<String>,
    }
    let parsed: GoogleUserinfo =
        serde_json::from_value(v.clone()).map_err(|e| ProfileError::Parse(e.to_string()))?;
    Ok(OAuthProfile {
        account_id: parsed.sub,
        email: parsed.email.ok_or(ProfileError::MissingField("email"))?,
        email_verified: parsed.email_verified.unwrap_or(false),
        name: parsed.name,
        image: parsed.picture,
    })
}

fn parse_github(v: &Value) -> Result<OAuthProfile, ProfileError> {
    // GitHub's `id` is a 64-bit integer.
    #[derive(Deserialize)]
    struct GithubUser {
        id: i64,
        email: Option<String>,
        name: Option<String>,
        login: Option<String>,
        avatar_url: Option<String>,
    }
    let parsed: GithubUser =
        serde_json::from_value(v.clone()).map_err(|e| ProfileError::Parse(e.to_string()))?;
    let email = parsed.email.ok_or(ProfileError::MissingField("email"))?;
    // GitHub doesn't surface verified status on the public user object — the
    // best signal we get is that the user opted to send `user:email` scope.
    // Treat email as unverified unless someone implements the additional
    // `/user/emails` lookup. Conservative.
    Ok(OAuthProfile {
        account_id: parsed.id.to_string(),
        email,
        email_verified: false,
        name: parsed.name.or(parsed.login),
        image: parsed.avatar_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn google_parses_minimal_userinfo() {
        let p = OAuthProfile::parse(
            Provider::Google,
            &json!({
                "sub": "1234567890",
                "email": "alice@example.com",
                "email_verified": true,
                "name": "Alice"
            }),
        )
        .unwrap();
        assert_eq!(p.account_id, "1234567890");
        assert_eq!(p.email, "alice@example.com");
        assert!(p.email_verified);
        assert_eq!(p.name.as_deref(), Some("Alice"));
    }

    #[test]
    fn google_rejects_missing_email() {
        let r = OAuthProfile::parse(Provider::Google, &json!({ "sub": "x" }));
        assert!(matches!(r, Err(ProfileError::MissingField("email"))));
    }

    #[test]
    fn github_falls_back_to_login_if_name_missing() {
        let p = OAuthProfile::parse(
            Provider::Github,
            &json!({
                "id": 42,
                "email": "bob@example.com",
                "login": "bobby"
            }),
        )
        .unwrap();
        assert_eq!(p.account_id, "42");
        assert_eq!(p.name.as_deref(), Some("bobby"));
        assert!(!p.email_verified, "github never claims verified");
    }
}
