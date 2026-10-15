//! The signed-in user's API keys.

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::{ButtonVariant, button};
use crate::components::card::{card, card_content, card_header, card_title};
use crate::components::input::input;
use crate::components::label::label;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::{ApiKeyItem, ConsoleError};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;

#[derive(Deserialize, Default)]
pub(crate) struct KeyForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    intent: String,
}

#[page("/console/access/api-keys")]
pub(crate) async fn keys_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match state.host.api_keys(headers(cx)).await {
        Ok(keys) => Ok(view! { render_keys(keys: keys, secret: None, banner: None) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { render_keys(keys: Vec::new(), secret: None, banner: Some(detail)) }.boxed())
        }
    }
}

#[page(POST "/console/access/api-keys")]
pub(crate) async fn keys_submit(cx: &Cx, Form(form): Form<KeyForm>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if form.intent == "revoke" {
        match state.host.revoke_api_key(headers(cx), &form.id).await {
            Ok(()) => {
                match state.host.api_keys(headers(cx)).await {
                    Ok(keys) => {
                        Ok(view! { render_keys(keys: keys, secret: None, banner: None) }.boxed())
                    }
                    Err(err) => {
                        let detail = err.to_string();
                        Ok(view! { render_keys(keys: Vec::new(), secret: None, banner: Some(detail)) }.boxed())
                    }
                }
            }
            Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
            Err(err) => {
                match state.host.api_keys(headers(cx)).await {
                    Ok(keys) => {
                        let detail = err.to_string();
                        Ok(
                            view! { render_keys(keys: keys, secret: None, banner: Some(detail)) }
                                .boxed(),
                        )
                    }
                    Err(load_err) => {
                        let detail = load_err.to_string();
                        Ok(view! { render_keys(keys: Vec::new(), secret: None, banner: Some(detail)) }.boxed())
                    }
                }
            }
        }
    } else {
        let name = if form.name.trim().is_empty() {
            None
        } else {
            Some(form.name.trim().to_owned())
        };
        match state.host.create_api_key(headers(cx), name).await {
            Ok(created) => Ok(view! {
                render_keys(keys: created.keys, secret: Some(created.secret), banner: None)
            }
            .boxed()),
            Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
            Err(err) => {
                match state.host.api_keys(headers(cx)).await {
                    Ok(keys) => {
                        let detail = err.to_string();
                        Ok(
                            view! { render_keys(keys: keys, secret: None, banner: Some(detail)) }
                                .boxed(),
                        )
                    }
                    Err(load_err) => {
                        let detail = load_err.to_string();
                        Ok(view! { render_keys(keys: Vec::new(), secret: None, banner: Some(detail)) }.boxed())
                    }
                }
            }
        }
    }
}

#[component]
async fn render_keys(
    keys: Vec<ApiKeyItem>,
    secret: Option<String>,
    banner: Option<String>,
) -> Result<impl View> {
    let empty = keys.is_empty();
    let toolbar = if keys.len() == 1 {
        "1 key".to_owned()
    } else {
        format!("{} keys", keys.len())
    };
    Ok(view! {
        page_header(
            title: "API keys".to_owned(),
            subtitle: Some(
                "Keys for your account. A new secret is shown once, then only a prefix is kept."
                    .to_owned(),
            ),
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't update keys")
                alert_description((banner))
            )
        }
        if let Some(secret) = secret {
            alert(
                alert_title("Copy this secret now")
                alert_description((secret))
            )
        }
        card(
            card_header(card_title("Create key"))
            card_content(
                <form method="post" action="/console/access/api-keys" class="flex max-w-xl flex-col gap-3">
                    <input type="hidden" name="intent" value="create">
                    label(attrs: topcoat::view::attributes! { for="key-name" }, "Name")
                    input(attrs: topcoat::view::attributes! {
                        id="key-name"
                        name="name"
                        type="text"
                        placeholder="optional"
                    })
                    button(attrs: topcoat::view::attributes! { type="submit" }, "Create key")
                </form>
            )
        )
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm text-muted-foreground">(toolbar)</p>
            </div>
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No keys yet."</p>
            } else {
                table(
                    table_header(
                        table_row(
                            table_head("Name")
                            table_head("Prefix")
                            table_head("Created")
                            table_head("")
                        )
                    )
                    table_body(
                        for key in &keys {
                            table_row(
                                table_cell((key.name.as_str()))
                                table_cell(<span class="font-mono text-xs">(key.prefix.as_str())</span>)
                                table_cell((key.created.as_str()))
                                table_cell(
                                    <form method="post" action="/console/access/api-keys" class="flex justify-end">
                                        <input type="hidden" name="intent" value="revoke">
                                        <input type="hidden" name="id" value=(key.id.as_str())>
                                        button(
                                            variant: ButtonVariant::Outline,
                                            attrs: topcoat::view::attributes! { type="submit" },
                                            "Revoke"
                                        )
                                    </form>
                                )
                            )
                        }
                    )
                )
            }
        )
    })
}
