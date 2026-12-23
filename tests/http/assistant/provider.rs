//! Runs against a local stand-in for a provider, for behaviour the SDK fakes can't show.

use std::time::Duration;

use app::ai::failure::{FailureKind, RunFailure};
use app::ai::{AssistantAgent, Identity};
use app::http::handlers::assistant::messages;
use laravel::ai::{Agent, ProviderError, ProviderTarget};
use laravel::config::ai::{OpenAiCompatible, ProviderConfig};
use laravel::http::client;
use laravel::prelude::IntoResponse;
use laravel::stream::StreamExt;
use laravel::testing::prelude::*;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};

use super::admin;

const SECRET: &str = "sk-live-secret-value";

async fn respond(listener: &TcpListener) -> laravel::Result<laravel::axum::body::Body> {
    let config = OpenAiCompatible::new(format!("http://{}/v1", listener.local_addr()?));
    let provider = ProviderTarget::from(ProviderConfig::OpenAiCompatible(config));

    let stream = AssistantAgent::new(&Identity::LocalCli, provider)
        .await?
        .for_user(&Identity::LocalCli)
        .prompt("Hi")
        .stream();

    Ok(messages::event_stream("openai".into(), stream)
        .into_response()
        .into_http()
        .into_body())
}

async fn accept(listener: &TcpListener) -> std::io::Result<TcpStream> {
    let (mut socket, _) = listener.accept().await?;
    let mut buffer = [0; 1024];
    let read = socket.read(&mut buffer).await?;
    assert!(read > 0, "the provider received no request");

    Ok(socket)
}

#[laravel::test]
async fn dropping_the_response_cancels_the_provider_request(_app: Application) -> laravel::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut body = respond(&listener).await?.into_data_stream();

    let mut socket = tokio::select! {
        socket = accept(&listener) => socket?,
        event = async { while body.next().await.is_some() {} } => panic!("the stream ended early: {event:?}"),
    };

    drop(body);

    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), socket.read_to_end(&mut rest))
        .await
        .expect("the provider connection should close when the client leaves")
        .ok();

    Ok(())
}

async fn fail_with(app: &Application, status: u16) -> laravel::Result<laravel::testing::TestResponse> {
    let user = admin().await?;
    let error = json!({ "error": { "message": format!("Incorrect API key provided: {SECRET}") } });
    let _provider = client::fake().with("*", client::response().status(status).json(error));

    Ok(app
        .post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "Hi" }))
        .await)
}

#[laravel::test]
async fn a_rejected_key_is_named_and_reported_without_the_providers_text(app: Application) -> laravel::Result<()> {
    let response = fail_with(&app, 401).await?;

    response
        .assert_ok()
        .assert_see("event: error")
        .assert_see("The provider rejected this key.")
        .assert_dont_see(SECRET)
        .assert_reported::<RunFailure>()
        .assert_not_reported::<ProviderError>();

    Ok(())
}

#[laravel::test]
async fn an_unexplained_failure_gets_a_general_message(app: Application) -> laravel::Result<()> {
    fail_with(&app, 400)
        .await?
        .assert_ok()
        .assert_see(FailureKind::Other.message())
        .assert_dont_see(SECRET);

    Ok(())
}
