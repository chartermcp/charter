//! Charter's Assistant: provider resolution, stored keys, conversations and the read-only agent.

pub mod conversations;
pub mod failure;
mod identity;
pub mod keys;
pub mod metrics;
pub mod providers;
pub mod tools;
pub mod trail;

use laravel::ai::{self, Agent, AgentOptions, Tools};
use laravel::time::ToSpan;

pub use identity::Identity;
pub use tools::AssistantAgent;

const RUN_TIMEOUT_MINUTES: i64 = 2;

const INSTRUCTIONS: &str = "\
You are Charter's Assistant. Help the operator understand the resources, fields and records in this \
Charter application.

Look things up with the read-only tools before you answer, and never guess. You cannot create, change \
or delete anything. Only report data the tools return, and say so when a tool reports that access is \
not allowed.

Write the answer in GitHub-flavoured Markdown:
- Start with a short summary that answers the question.
- When the answer includes records, show them in a Markdown table with one column per relevant readable \
field. If there are more records than you show, say how many there are in total.
- When the operator would need to check a filter, a schema or a payload, include it in a fenced code \
block with a language, such as ```json.
- Leave out steps you took, because the operator already sees each tool call.";

#[ai::agent]
impl Agent for AssistantAgent {
    fn instructions(&self) -> String {
        INSTRUCTIONS.into()
    }

    fn options(&self) -> AgentOptions {
        AgentOptions::default()
            .provider(self.provider.clone())
            .max_steps(8)
            .timeout(RUN_TIMEOUT_MINUTES.minutes())
    }

    fn tools(&self) -> Tools<Self> {
        ai::tools![
            tools::list_resources,
            tools::describe_resource,
            tools::list_records,
            tools::show_record
        ]
    }
}
