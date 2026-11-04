use super::article::article_from_doc;
use super::md::{self, DocFile};
use topcoat::{
    Result,
    router::page,
    view::{View, view},
};

fn load(source: &'static str) -> DocFile {
    md::parse(source)
}

#[page("/docs/")]
pub async fn why_charter() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/why-charter.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/why-charter/")]
pub async fn why_charter_alias() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/why-charter.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/config-file/")]
pub async fn config_file() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/config-file.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/resources/")]
pub async fn resources() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/resources.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/roles-and-permissions/")]
pub async fn roles_and_permissions() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/roles-and-permissions.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/mcp/")]
pub async fn mcp() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/mcp.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/rest-api/")]
pub async fn rest_api() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/rest-api.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/cli/")]
pub async fn cli() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/cli.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/organizations/")]
pub async fn organizations() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/organizations.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/invitations/")]
pub async fn invitations() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/invitations.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/sso/")]
pub async fn sso() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/sso.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/mail/")]
pub async fn mail() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/mail.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/openapi/")]
pub async fn openapi() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/openapi.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/realtime/")]
pub async fn realtime() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/realtime.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/webhooks/")]
pub async fn webhooks() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/webhooks.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/errors/")]
pub async fn errors() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/errors.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/requirements/")]
pub async fn requirements() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/requirements.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/environment-variables/")]
pub async fn environment_variables() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/environment-variables.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/opentelemetry/")]
pub async fn opentelemetry() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/opentelemetry.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/docker/")]
pub async fn docker() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/docker.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/install-on-ubuntu/")]
pub async fn install_on_ubuntu() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/install-on-ubuntu.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/mutual-tls-cloudflare/")]
pub async fn mutual_tls_cloudflare() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/mutual-tls-cloudflare.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

/// Former combined guide URL; keep serving the Cloudflare mTLS article.
#[page("/docs/vps-setup/")]
pub async fn vps_setup_alias() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/mutual-tls-cloudflare.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/digitalocean-app-platform/")]
pub async fn digitalocean_app_platform() -> Result<impl View> {
    let doc = load(include_str!(
        "../../content/docs/digitalocean-app-platform.md"
    ));
    Ok(view! { article_from_doc(doc: doc) })
}
