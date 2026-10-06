//! CSV import runs the server has already accepted.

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
use crate::host::ImportRun;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/import")]
pub(crate) async fn import_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.imports(headers(cx)).await) {
        Outcome::Ready(runs) => Ok(view! { cx => render_imports(runs: runs) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => Ok(view! { cx => unavailable(title: "Import".to_owned()) }.boxed()),
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Import".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_imports(runs: Vec<ImportRun>) -> Result<impl View> {
    let empty = runs.is_empty();
    let count = count_label(runs.len(), "import", "imports");
    Ok(view! {
        page_header(
            title: "Import".to_owned(),
            subtitle: Some("CSV batches already accepted for a resource.".to_owned()),
        )
        if empty {
            <p class="text-sm text-muted-foreground">"No CSV imports yet."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Resource")
                            table_head("Status")
                            table_head("Rows")
                            table_head("Created")
                        )
                    )
                    table_body(
                        for run in &runs {
                            import_row(run: run)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn import_row(run: &ImportRun) -> Result<impl View> {
    let rows = run.rows.to_string();
    Ok(view! {
        table_row(
            table_cell(
                <span class="font-medium">(run.resource.as_str())</span>
            )
            table_cell((run.status.as_str()))
            table_cell((rows))
            table_cell((run.created.as_str()))
        )
    })
}
