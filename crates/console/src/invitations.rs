//! Guest page to accept an organization invitation.

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::request::headers;
use topcoat::router::{page, query_params};
use topcoat::view::{View, ViewExt, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::button;
use crate::components::card::{card, card_content, card_description, card_header, card_title};
use crate::components::input::input;
use crate::components::label::label;
use crate::host::ConsoleError;
use crate::state::ConsoleState;

#[query_params]
struct AcceptQuery {
    token: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct AcceptForm {
    #[serde(default)]
    token: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    password: String,
}

#[page("/console/invitations/accept")]
pub(crate) async fn accept_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if !state.org_features.invitations {
        return Ok(view! {
            render_accept(
                token: String::new(),
                error: Some("Invitations aren't available on this server.".to_owned()),
            )
        }
        .boxed());
    }
    let token = query_params::<AcceptQuery>(cx)
        .map(|query| query.token.clone().unwrap_or_default())
        .unwrap_or_default();
    Ok(view! { render_accept(token: token, error: None) }.boxed())
}

#[page(POST "/console/invitations/accept")]
pub(crate) async fn accept_submit(cx: &Cx, Form(form): Form<AcceptForm>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let token = form.token.trim().to_owned();
    if !state.org_features.invitations {
        return Ok(view! {
            render_accept(
                token: token,
                error: Some("Invitations aren't available on this server.".to_owned()),
            )
        }
        .boxed());
    }
    if token.is_empty() {
        return Ok(view! {
            render_accept(
                token: String::new(),
                error: Some("This invitation link is missing its token.".to_owned()),
            )
        }
        .boxed());
    }
    let name = form.name.trim();
    let name = if name.is_empty() { None } else { Some(name) };
    let password = form.password.trim();
    let password = if password.is_empty() {
        None
    } else {
        Some(password)
    };
    match state.host.accept_invitation(&token, name, password).await {
        Ok(()) => {
            let signed_in = state
                .host
                .viewer(headers(cx))
                .await
                .ok()
                .flatten()
                .is_some();
            if signed_in {
                Err(see_other("/console").into())
            } else {
                Err(see_other("/console/sign-in?accepted=1").into())
            }
        }
        Err(err) => {
            let detail = message(&err);
            Ok(view! { render_accept(token: token, error: Some(detail)) }.boxed())
        }
    }
}

fn message(err: &ConsoleError) -> String {
    match err {
        ConsoleError::Invalid(text) => text.clone(),
        ConsoleError::Unauthenticated
        | ConsoleError::Forbidden
        | ConsoleError::NotFound
        | ConsoleError::Fields(_)
        | ConsoleError::Unavailable => err.to_string(),
    }
}

#[component]
async fn render_accept(token: String, error: Option<String>) -> Result<impl View> {
    Ok(view! {
        card(
            card_header(
                card_title("Accept invitation")
                card_description(
                    "Join the organization. Set a password if you don't have an account yet."
                )
            )
            card_content(
                <form method="post" action="/console/invitations/accept" class="flex flex-col gap-4">
                    <input type="hidden" name="token" value=(token.as_str())>
                    if let Some(error) = error {
                        alert(
                            variant: AlertVariant::Destructive,
                            alert_title("Couldn't accept invitation")
                            alert_description((error))
                        )
                    }
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="invite-name" }, "Name")
                        input(attrs: topcoat::view::attributes! {
                            id="invite-name"
                            name="name"
                            type="text"
                            autocomplete="name"
                            placeholder="optional if you already have an account"
                        })
                    </div>
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="invite-password" }, "Password")
                        input(attrs: topcoat::view::attributes! {
                            id="invite-password"
                            name="password"
                            type="password"
                            autocomplete="new-password"
                            placeholder="optional if you already have an account"
                        })
                    </div>
                    button(attrs: topcoat::view::attributes! { type="submit" }, "Accept invitation")
                </form>
            )
        )
    })
}
