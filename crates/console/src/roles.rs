//! Roles named on accounts, and the permissions that mention them.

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
use crate::host::RoleItem;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/access/roles")]
pub(crate) async fn roles_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.roles(headers(cx)).await) {
        Outcome::Ready(roles) => Ok(view! { cx => render_roles(roles: roles) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => Ok(view! { cx => unavailable(title: "Roles".to_owned()) }.boxed()),
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Roles".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_roles(roles: Vec<RoleItem>) -> Result<impl View> {
    let empty = roles.is_empty();
    let count = count_label(roles.len(), "role", "roles");
    Ok(view! {
        page_header(
            title: "Roles".to_owned(),
            subtitle: Some(
                "Roles named on accounts, and the permissions that mention them.".to_owned(),
            ),
        )
        if empty {
            <p class="text-sm text-muted-foreground">"No roles yet."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Role")
                            table_head("Accounts")
                            table_head("Permissions")
                        )
                    )
                    table_body(
                        for role in &roles {
                            role_row(role: role)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn role_row(role: &RoleItem) -> Result<impl View> {
    let accounts = role.users.to_string();
    let grants = if role.grants.is_empty() {
        "No permissions".to_owned()
    } else {
        role.grants.join(", ")
    };
    Ok(view! {
        table_row(
            table_cell(
                <span class="font-medium">(role.name.as_str())</span>
            )
            table_cell((accounts))
            table_cell((grants))
        )
    })
}
