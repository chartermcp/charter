//! Recent rows from the ledger.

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
use crate::host::AuditItem;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/monitor/audit")]
pub(crate) async fn audit_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.audit(headers(cx)).await) {
        Outcome::Ready(rows) => Ok(view! { cx => render_audit(rows: rows) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => Ok(view! { cx => unavailable(title: "Audit".to_owned()) }.boxed()),
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Audit".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_audit(rows: Vec<AuditItem>) -> Result<impl View> {
    let empty = rows.is_empty();
    let count = count_label(rows.len(), "record", "records");
    Ok(view! {
        page_header(
            title: "Audit".to_owned(),
            subtitle: Some("Recent changes recorded in the ledger.".to_owned()),
        )
        if empty {
            <p class="text-sm text-muted-foreground">"No audit records yet."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("When")
                            table_head("Action")
                            table_head("Subject")
                            table_head("Object")
                        )
                    )
                    table_body(
                        for row in &rows {
                            audit_row(row: row)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn audit_row(row: &AuditItem) -> Result<impl View> {
    Ok(view! {
        table_row(
            table_cell((row.at.as_str()))
            table_cell(
                <span class="font-medium">(row.action.as_str())</span>
            )
            table_cell((row.subject.as_str()))
            table_cell((row.object.as_str()))
        )
    })
}
