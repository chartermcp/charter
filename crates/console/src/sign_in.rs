//! Email and password sign-in, and sign-out.

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::{redirect, see_other};
use topcoat::router::request::{headers, remote_addr};
use topcoat::router::{page, query_params, route};
use topcoat::view::{View, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::button;
use crate::components::card::{card, card_content, card_description, card_header, card_title};
use crate::components::input::input;
use crate::components::label::label;
use crate::host::ConsoleError;
use crate::state::ConsoleState;
use crate::ui::{apply_cookies, lift};

#[derive(Deserialize)]
pub(crate) struct SignInForm {
    email: String,
    password: String,
}

#[query_params]
struct SignInQuery {
    accepted: Option<String>,
}

#[page("/console/sign-in")]
pub(crate) async fn sign_in_page(cx: &Cx) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if state
        .host
        .viewer(headers(cx))
        .await
        .map_err(lift)?
        .is_some()
    {
        return Err(redirect("/console").into());
    }
    let display_name = state.display_name.clone();
    let sso = state.org_features.sso;
    let accepted = query_params::<SignInQuery>(cx).is_ok_and(|query| {
        query
            .accepted
            .as_deref()
            .is_some_and(|value| !value.is_empty() && value != "0" && value != "false")
    });
    Ok(view! {
        render_sign_in(
            display_name: display_name,
            error: None,
            accepted: accepted,
            sso: sso,
        )
    })
}

#[page(POST "/console/sign-in")]
pub(crate) async fn sign_in_submit(cx: &Cx, Form(form): Form<SignInForm>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let peer = remote_addr(cx).map(|addr| addr.ip());
    match state.host.sign_in(&form.email, &form.password, peer).await {
        Ok(update) => {
            apply_cookies(cx, &update).map_err(lift)?;
            Err(see_other("/console").into())
        }
        Err(err) => {
            let display_name = state.display_name.clone();
            let detail = message(&err);
            let sso = state.org_features.sso;
            Ok(view! {
                render_sign_in(
                    display_name: display_name,
                    error: Some(detail),
                    accepted: false,
                    sso: sso,
                )
            })
        }
    }
}

#[route(POST "/console/sign-out")]
pub(crate) async fn sign_out_submit(cx: &Cx) -> Result<()> {
    let state: &ConsoleState = app_context(cx);
    let update = state.host.sign_out(headers(cx)).await.map_err(lift)?;
    apply_cookies(cx, &update).map_err(lift)?;
    Err(see_other("/console/sign-in").into())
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
async fn render_sign_in(
    display_name: String,
    error: Option<String>,
    accepted: bool,
    sso: bool,
) -> Result<impl View> {
    let heading = if display_name.is_empty() {
        "Sign in".to_owned()
    } else {
        format!("Sign in to {display_name}")
    };
    Ok(view! {
        <div class="flex flex-col gap-6">
            card(
                card_header(
                    card_title((heading))
                    card_description("Use the email and password for your account.")
                )
                card_content(
                    <form method="post" action="/console/sign-in" class="flex flex-col gap-4">
                        if accepted {
                            alert(
                                alert_title("Invitation accepted")
                                alert_description("Sign in to open the console.")
                            )
                        }
                        if let Some(error) = error {
                            alert(
                                variant: AlertVariant::Destructive,
                                alert_title("Sign-in failed")
                                alert_description((error))
                            )
                        }
                        <div class="flex flex-col gap-2">
                            label(attrs: topcoat::view::attributes! { for="email" }, "Email")
                            input(attrs: topcoat::view::attributes! {
                                id="email"
                                name="email"
                                type="email"
                                autocomplete="username"
                                required="required"
                            })
                        </div>
                        <div class="flex flex-col gap-2">
                            label(attrs: topcoat::view::attributes! { for="password" }, "Password")
                            input(attrs: topcoat::view::attributes! {
                                id="password"
                                name="password"
                                type="password"
                                autocomplete="current-password"
                                required="required"
                            })
                        </div>
                        button(attrs: topcoat::view::attributes! { type="submit" }, "Sign in")
                    </form>
                )
            )
            if sso {
                card(
                    card_header(
                        card_title("Sign in with SSO")
                        card_description("Use your organization's email domain.")
                    )
                    card_content(
                        <form
                            method="get"
                            action="/api/orgs/sso/authorize"
                            class="flex flex-col gap-4"
                        >
                            <input type="hidden" name="callbackURL" value="/console">
                            <div class="flex flex-col gap-2">
                                label(
                                    attrs: topcoat::view::attributes! { for="sso-domain" },
                                    "Email domain"
                                )
                                input(attrs: topcoat::view::attributes! {
                                    id="sso-domain"
                                    name="domain"
                                    type="text"
                                    placeholder="example.com"
                                    required="required"
                                })
                            </div>
                            button(
                                attrs: topcoat::view::attributes! { type="submit" },
                                "Continue with SSO"
                            )
                        </form>
                    )
                )
            }
        </div>
    })
}
