use std::env;
use std::process::ExitCode;

use release_checkout::{Error, Inputs, Outcome, fetch_webhook_payload, resolve};

fn main() -> ExitCode {
    match run() {
        Ok(Outcome::Tag(tag)) => {
            println!("{tag}");
            ExitCode::SUCCESS
        }
        Ok(Outcome::Skip(reason)) => {
            eprintln!("{reason}");
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<Outcome, Error> {
    let inputs = Inputs {
        release_tag: env_var("RELEASE_TAG"),
        circle_tag: env_var("CIRCLE_TAG"),
        event_name: env_var("PIPELINE_EVENT_NAME"),
    };

    let webhook_payload = if inputs.release_tag.trim().is_empty()
        && inputs.circle_tag.trim().is_empty()
        && inputs.event_name.trim() == "custom_webhook"
    {
        fetch_webhook_payload(&env_var("CIRCLE_TOKEN"), &env_var("CIRCLE_PIPELINE_ID"))?
    } else {
        None
    };

    resolve(&inputs, webhook_payload.as_ref())
}

fn env_var(name: &str) -> String {
    env::var(name).unwrap_or_default()
}
