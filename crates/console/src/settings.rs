//! Process settings an operator can read. Nothing here is editable.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::card::card;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::SettingItem;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, outcome};

#[page("/console/configure/settings")]
pub(crate) async fn settings_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.settings(headers(cx)).await) {
        Outcome::Ready(rows) => Ok(view! { cx => render_settings(rows: rows) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => {
            Ok(view! { cx => unavailable(title: "Settings".to_owned()) }.boxed())
        }
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Settings".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_settings(rows: Vec<SettingItem>) -> Result<impl View> {
    Ok(view! {
        page_header(
            title: "Settings".to_owned(),
            subtitle: Some("How this process is running. Secrets are not shown.".to_owned()),
        )
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            table(
                table_header(
                    table_row(
                        table_head("Setting")
                        table_head("Value")
                    )
                )
                table_body(
                    for row in &rows {
                        setting_row(row: row)
                    }
                )
            )
        )
    })
}

#[component]
async fn setting_row(row: &SettingItem) -> Result<impl View> {
    Ok(view! {
        table_row(
            table_cell(
                <span class="font-medium">(row.label.as_str())</span>
            )
            table_cell((row.value.as_str()))
        )
    })
}
