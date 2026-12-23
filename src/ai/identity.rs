//! Who an Assistant run acts for.

use laravel::ai::Participant;
use laravel::model::Model;
use laravel::str::Uuid;

use crate::models::User;

const CLI_PARTICIPANT_TYPE: &str = "charter_cli";
const CLI_PARTICIPANT_ID: &str = "local";

/// A signed-in console user, or the operator running `charter assistant` on this machine.
///
/// Each owns its conversations separately. The local operator has no user record, so personal keys
/// never apply to it.
#[derive(Clone, Debug)]
pub enum Identity {
    User(Box<User>),
    LocalCli,
}

impl Identity {
    pub fn user_id(&self) -> Option<Uuid> {
        match self {
            Self::User(user) => Some(user.id),
            Self::LocalCli => None,
        }
    }
}

impl From<&User> for Identity {
    fn from(user: &User) -> Self {
        Self::User(Box::new(user.clone()))
    }
}

impl Participant for &Identity {
    fn participant_identity(self) -> (String, String) {
        match self {
            Identity::User(user) => (User::META.morph.to_owned(), user.id.to_string()),
            Identity::LocalCli => (CLI_PARTICIPANT_TYPE.to_owned(), CLI_PARTICIPANT_ID.to_owned()),
        }
    }
}
