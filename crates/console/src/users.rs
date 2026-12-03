//! Accounts that can sign in.

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::badge::{BadgeVariant, badge};
use crate::components::card::card;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::UserItem;
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

#[page("/console/access/users")]
pub(crate) async fn users_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match outcome(state.host.users(headers(cx)).await) {
        Outcome::Ready(users) => Ok(view! { cx => render_users(users: users) }.boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => Ok(view! { cx => unavailable(title: "Users".to_owned()) }.boxed()),
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Users".to_owned(), detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_users(users: Vec<UserItem>) -> Result<impl View> {
    let empty = users.is_empty();
    let count = count_label(users.len(), "account", "accounts");
    Ok(view! {
        page_header(
            title: "Users".to_owned(),
            subtitle: Some("Accounts that can sign in.".to_owned()),
        )
        if empty {
            <p class="text-sm text-muted-foreground">"No accounts."</p>
        } else {
            card(
                attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
                <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                    <p class="text-sm text-muted-foreground tabular-nums">(count)</p>
                </div>
                table(
                    table_header(
                        table_row(
                            table_head("Name")
                            table_head("Email")
                            table_head("Roles")
                            table_head("Status")
                        )
                    )
                    table_body(
                        for user in &users {
                            user_row(user: user)
                        }
                    )
                )
            )
        }
    })
}

#[component]
async fn user_row(user: &UserItem) -> Result<impl View> {
    let roles = if user.roles.is_empty() {
        "None".to_owned()
    } else {
        user.roles.clone()
    };
    let roles_title = roles.clone();
    let operator = user.operator;
    let banned = user.banned;
    Ok(view! {
        table_row(
            table_cell(
                attrs: topcoat::view::attributes! { class="max-w-[14rem]" },
                <span class="font-medium" title=(user.name.as_str())>(user.name.as_str())</span>
            )
            table_cell(
                attrs: topcoat::view::attributes! { class="max-w-[18rem]" },
                <span title=(user.email.as_str())>(user.email.as_str())</span>
            )
            table_cell(
                attrs: topcoat::view::attributes! { class="max-w-[12rem]" },
                <span title=(roles_title.as_str())>(roles)</span>
            )
            table_cell(
                <div class="flex flex-wrap gap-1.5">
                    if operator {
                        badge(variant: BadgeVariant::Secondary, "operator")
                    }
                    if banned {
                        badge(variant: BadgeVariant::Destructive, "banned")
                    }
                </div>
            )
        )
    })
}
