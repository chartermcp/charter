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

#[page("/docs/install/")]
pub async fn install() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/install.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/quickstart/")]
pub async fn quickstart() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/quickstart.md"));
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

#[page("/docs/openapi/")]
pub async fn openapi() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/openapi.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/errors/")]
pub async fn errors() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/errors.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/environment-variables/")]
pub async fn environment_variables() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/environment-variables.md"));
    Ok(view! { article_from_doc(doc: doc) })
}

#[page("/docs/cloudflare-vps/")]
pub async fn cloudflare_vps() -> Result<impl View> {
    let doc = load(include_str!("../../content/docs/cloudflare-vps.md"));
    Ok(view! { article_from_doc(doc: doc) })
}
