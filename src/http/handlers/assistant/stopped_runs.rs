//! Runs their owner stopped. Closing the stream cancels a run, but looks the same as a lost
//! connection, so the browser also says that it meant to.

use std::time::Duration;

use laravel::auth::Authenticated;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::hide_when_env_disabled;
use crate::ai::{Identity, conversations};
use crate::models::User;

const ATTEMPTS: u8 = 10;
const RETRY_AFTER: Duration = Duration::from_millis(50);

#[laravel::input]
#[validate(authenticated)]
pub struct StoppedRunInput {
    pub run_id: Uuid,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
    Valid(input): Valid<StoppedRunInput>,
) -> laravel::Result<StatusCode> {
    hide_when_env_disabled()?;

    let identity = Identity::from(&user);

    if conversations::remembered(&identity, &id).await?.is_none() {
        return Err(laravel::abort(404));
    }

    // The SDK saves the prompt just after the response starts, so an instant stop can arrive first.
    for _ in 0..ATTEMPTS {
        if conversations::stop_run(&identity, &id, input.run_id).await? {
            return Ok(StatusCode::NO_CONTENT);
        }
        tokio::time::sleep(RETRY_AFTER).await;
    }

    Err(laravel::abort(404))
}
