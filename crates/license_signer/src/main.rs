//! `charter-license-signer` mints license keys after payment.
//!
//! The Charter CLI does not create keys. This process does, and it writes
//! them onto a Charter server we run.

// Stdout is the product: the signing key, the trusted-key line, and the
// Checkout URL. Tracing would hide them from a shell pipeline.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use clap::Parser;
use clap::Subcommand;
use license::Signer;
use license::generate_signer;
use license_signer::ApplyError;
use license_signer::CharterClient;
use license_signer::CheckoutRequest;
use license_signer::apply_payment;
use license_signer::checkout_form;
use license_signer::parse_event;
use license_signer::verify_signature;

const DEFAULT_KID: &str = "charter-license-1";

#[derive(Parser)]
#[command(name = "charter-license-signer", about = "Mint Charter license keys")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print a new signing key. The private half is not stored.
    Keygen,
    /// Open a Stripe Checkout session and print its URL.
    Checkout(CheckoutArgs),
    /// Receive Stripe webhooks and write licenses to Charter.
    Serve(ServeArgs),
}

#[derive(clap::Args)]
struct CheckoutArgs {
    #[arg(long)]
    user_id: String,
    #[arg(long)]
    email: String,
    #[arg(long)]
    plan: String,
    #[arg(long)]
    org_id: Option<String>,
    #[arg(long, env = "STRIPE_SECRET_KEY")]
    stripe_secret_key: String,
    #[arg(long, env = "STRIPE_PRICE_ID")]
    price_id: String,
    #[arg(long, env = "STRIPE_SUCCESS_URL")]
    success_url: String,
    #[arg(long, env = "STRIPE_CANCEL_URL")]
    cancel_url: String,
}

#[derive(clap::Args)]
struct ServeArgs {
    #[arg(long, env = "CHARTER_LICENSE_SIGNING_KEY")]
    signing_key: String,
    #[arg(long, env = "CHARTER_LICENSE_SIGNING_KID", default_value = DEFAULT_KID)]
    kid: String,
    #[arg(long, env = "STRIPE_WEBHOOK_SECRET")]
    webhook_secret: String,
    #[arg(long, env = "CHARTER_LICENSE_API_URL")]
    api_url: String,
    #[arg(long, env = "CHARTER_LICENSE_API_KEY")]
    api_key: String,
    #[arg(long, env = "SIGNER_ADDR", default_value = "127.0.0.1:8088")]
    addr: SocketAddr,
}

#[derive(Clone)]
struct AppState {
    signer: Arc<Signer>,
    webhook_secret: String,
    directory: Arc<CharterClient>,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Keygen => keygen(),
        Command::Checkout(args) => checkout(&args),
        Command::Serve(args) => serve(&args),
    }
}

fn keygen() -> ExitCode {
    let signer = match generate_signer(DEFAULT_KID) {
        Ok(signer) => signer,
        Err(err) => {
            eprintln!("could not generate a signing key: {err}");
            return ExitCode::from(1);
        }
    };
    println!("kid={DEFAULT_KID}");
    println!("CHARTER_LICENSE_SIGNING_KEY={}", signer.secret_b64());
    println!("CHARTER_LICENSE_TRUSTED_KEYS={DEFAULT_KID}:{}", signer.public_b64());
    ExitCode::SUCCESS
}

fn checkout(args: &CheckoutArgs) -> ExitCode {
    let form = checkout_form(&CheckoutRequest {
        user_id: &args.user_id,
        email: &args.email,
        plan: &args.plan,
        org_id: args.org_id.as_deref(),
        price_id: &args.price_id,
        success_url: &args.success_url,
        cancel_url: &args.cancel_url,
    });
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .connect_timeout(std::time::Duration::from_secs(3))
        .tls_certs_only(
            webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .filter_map(|der| reqwest::Certificate::from_der(der.as_ref()).ok()),
        )
        .build()
    {
        Ok(client) => client,
        Err(err) => {
            eprintln!("http client: {err}");
            return ExitCode::from(1);
        }
    };
    let response = match client
        .post("https://api.stripe.com/v1/checkout/sessions")
        .basic_auth(&args.stripe_secret_key, Some(""))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form)
        .send()
    {
        Ok(response) => response,
        Err(err) => {
            eprintln!("stripe request failed: {err}");
            return ExitCode::from(1);
        }
    };
    let status = response.status();
    let body = response.text().unwrap_or_default();
    if !status.is_success() {
        eprintln!("stripe returned {status}: {body}");
        return ExitCode::from(1);
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) else {
        eprintln!("stripe response was not JSON");
        return ExitCode::from(1);
    };
    let Some(url) = value.get("url").and_then(serde_json::Value::as_str) else {
        eprintln!("stripe response had no url");
        return ExitCode::from(1);
    };
    println!("{url}");
    ExitCode::SUCCESS
}

fn serve(args: &ServeArgs) -> ExitCode {
    let Ok(bytes) = STANDARD.decode(args.signing_key.trim()) else {
        eprintln!("CHARTER_LICENSE_SIGNING_KEY must be base64");
        return ExitCode::from(1);
    };
    if bytes.len() != 64 {
        eprintln!("CHARTER_LICENSE_SIGNING_KEY must be the base64 of a 64-byte key");
        return ExitCode::from(1);
    }
    let mut secret = [0u8; 64];
    secret.copy_from_slice(&bytes);
    let signer = match Signer::from_secret(args.kid.clone(), secret) {
        Ok(signer) => signer,
        Err(err) => {
            eprintln!("signing key was rejected: {err}");
            return ExitCode::from(1);
        }
    };
    let state = AppState {
        signer: Arc::new(signer),
        webhook_secret: args.webhook_secret.clone(),
        directory: Arc::new(match CharterClient::new(args.api_url.clone(), args.api_key.clone()) {
            Ok(client) => client,
            Err(err) => {
                eprintln!("charter client: {err}");
                return ExitCode::from(1);
            }
        }),
    };
    let app = Router::new().route("/stripe/webhook", post(webhook)).with_state(state);
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("runtime failed: {err}");
            return ExitCode::from(1);
        }
    };
    eprintln!("listening on http://{}", args.addr);
    let addr = args.addr;
    if let Err(err) = runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        axum::serve(listener, app).await
    }) {
        eprintln!("server stopped: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

async fn webhook(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> StatusCode {
    let Some(header) = headers.get("stripe-signature").and_then(|value| value.to_str().ok()) else {
        return StatusCode::BAD_REQUEST;
    };
    if verify_signature(&state.webhook_secret, header, &body, Utc::now().timestamp(), 300).is_err() {
        return StatusCode::BAD_REQUEST;
    }
    let Ok(text) = std::str::from_utf8(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let text = text.to_owned();
    let payment = match parse_event(&text) {
        Ok(payment) => payment,
        Err(ApplyError::Ignored) => return StatusCode::OK,
        Err(_) => return StatusCode::BAD_REQUEST,
    };
    let signer = Arc::clone(&state.signer);
    let directory = Arc::clone(&state.directory);
    let result =
        tokio::task::spawn_blocking(move || apply_payment(&payment, signer.as_ref(), directory.as_ref(), Utc::now()))
            .await;
    match result {
        Ok(Ok(_)) => StatusCode::OK,
        Ok(Err(_)) | Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
