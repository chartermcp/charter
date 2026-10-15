//! Application logs are not kept by Charter.

use topcoat::Result;
use topcoat::router::page;
use topcoat::view::{View, ViewExt, component, view};

use crate::page_chrome::page_header;

#[page("/console/monitor/logs")]
pub(crate) async fn logs_page() -> Result<impl View> {
    Ok(view! { render_logs() }.boxed())
}

#[component]
async fn render_logs() -> Result<impl View> {
    Ok(view! {
        page_header(
            title: "Logs".to_owned(),
            subtitle: Some("Application logs are not stored.".to_owned()),
        )
    })
}
