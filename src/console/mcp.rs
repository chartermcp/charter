use laravel::console::{Console, command};
use rmcp::ServiceExt;
use rmcp::transport::stdio;

use crate::mcp::Charter;

/// Serve the MCP server over stdio, so an MCP client can manage Charter as tools.
///
/// stdout carries the protocol, so this command prints nothing there and reports its status on stderr.
#[command("mcp:serve")]
pub async fn serve_mcp(console: &mut Console) -> laravel::Result<()> {
    let service = Charter::new()
        .serve(stdio())
        .await
        .map_err(|error| laravel::Error::msg(format!("could not start the MCP server: {error}")))?;

    console.info("Charter MCP server is running on stdio.");

    service
        .waiting()
        .await
        .map_err(|error| laravel::Error::msg(format!("the MCP server stopped unexpectedly: {error}")))?;

    Ok(())
}
