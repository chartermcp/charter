//! Quickstart with shared install commands and install-method panels.

use super::article::section_heading;
use crate::assets::INSTALL_METHOD_JS;
use crate::install_method::{
    InstallMethod, compose_up, doc_code, docker_dev, docker_mcp, docker_setup, install_commands,
    install_panel, read_from_request,
};
use crate::site::CHARTER_RELEASE;
use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, view},
};

#[page("/docs/quickstart/")]
pub async fn quickstart(cx: &Cx) -> Result<impl View> {
    let selected = read_from_request(cx);
    let setup = "mkdir acme-api && cd acme-api\ncharter setup --yes".to_owned();
    let setup_docker = format!("mkdir acme-api && cd acme-api\n{}", docker_setup());
    let compose = compose_up().to_owned();
    let run = "charter dev".to_owned();
    let run_docker = docker_dev();
    let banner = format!(
        "  Charter v{CHARTER_RELEASE} (dev)\n    ✓ REST      http://localhost:3000/v1\n    ✓ OpenAPI   http://localhost:3000/openapi.json\n    ✓ Docs      http://localhost:3000/docs\n    ✓ LLMs      http://localhost:3000/llms.txt\n    ✓ MCP       http://localhost:3000/mcp\n    ✓ MCP API   http://localhost:3000/v1/mcp\n    ✓ Worker    queues: default, imports, webhooks"
    );
    let mcp = "claude mcp add acme-api -- charter --env-file .env mcp\ncodex mcp add acme-api -- charter --env-file .env mcp\ngemini mcp add -s project acme-api -- charter --env-file .env mcp"
        .to_owned();
    let mcp_cmd = docker_mcp();
    let mcp_docker = format!(
        "claude mcp add acme-api -- {mcp_cmd}\ncodex mcp add acme-api -- {mcp_cmd}\ngemini mcp add -s project acme-api -- {mcp_cmd}"
    );
    let mcp_desktop = "{\n  \"mcpServers\": {\n    \"acme-api\": {\n      \"command\": \"charter\",\n      \"args\": [\"--env-file\", \".env\", \"mcp\"]\n    }\n  }\n}"
        .to_owned();
    let example_prompt = "Build a small library API with Charter Admin MCP.\n\nResources:\n- books: title (required, searchable), author (required), isbn (unique string), published_year (number), available (boolean, default true)\n- loans: book_id (relation to books), borrower_name (required), borrowed_at (datetime), returned_at (optional datetime)\n\nPermissions:\n- role librarian: full create, read, update, and delete on books and loans\n- role member: read books; create and read loans\n\nCreate the resources, fields, and permissions with the MCP tools. Do not write application code. When you finish, summarize what you created."
        .to_owned();

    Ok(view! {
        <article class="article">
            <span class="eyebrow">"Get started"</span>
            <h1>"Quickstart"</h1>
            <p class="lead">"Install Charter, start a local project, connect an operator agent, and commit the "<code>"charter.toml"</code>" it writes."</p>

            <section>
                section_heading(id: "install", title: "Install")
                <p>
                    "Install the Charter runtime first. The same steps live on the "
                    <a href="/docs/install/">"Install"</a>
                    " page."
                </p>
                install_commands(selected: selected)
            </section>

            <p
                class="install-method-lead"
                data-install-lead=""
                data-install-method="container"
                if selected != InstallMethod::Container { hidden="" }
            >
                "From here, container commands run through the image as your host user, with the project directory mounted at "
                <code>"/work"</code>
                ". "
                <code>"charter setup"</code>
                " writes "
                <code>"COOKIE_SIGNING_KEY"</code>
                " into "
                <code>".env"</code>
                ", which "
                <code>"dev --host 0.0.0.0"</code>
                " needs so the published port is reachable."
            </p>

            <section>
                section_heading(id: "set-up-the-project", title: "Set up the project")
                <p>
                    <code>"charter setup"</code>
                    " writes a "
                    <code>".env"</code>
                    " (Compose Postgres URL, signing key, MCP role), a "
                    <code>".gitignore"</code>
                    ", and a "
                    <code>"compose.yaml"</code>
                    " with Postgres. It is safe to re-run. It skips any file that already exists unless you pass "
                    <code>"--force"</code>
                    "."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: setup.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: setup.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: setup_docker, lang: Some("sh"))
                )
                <p>
                    "Start Compose so Postgres is ready:"
                </p>
                doc_code(code: compose, lang: Some("sh"))
                <details class="note note-info" open="">
                    <summary class="note-summary">
                        <span class="note-icon" aria-hidden="true"></span>
                        <span class="note-label">"Info"</span>
                        <span class="note-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="note-body">
                        <p>
                            <code>"charter dev"</code>
                            " also runs "
                            <code>"docker compose up -d postgres"</code>
                            " when Postgres is not already up. Starting Compose yourself is optional."
                        </p>
                    </div>
                </details>
                <p>
                    "If setup finds Claude Code, Codex, or Gemini CLI on your "
                    <code>"PATH"</code>
                    ", it prints the command that registers Charter with that agent."
                </p>
            </section>

            <section>
                section_heading(id: "run-charter", title: "Run Charter")
                <p>
                    <code>"charter dev"</code>
                    " starts every local surface and creates the first operator account."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: run.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: run.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: run_docker, lang: Some("sh"))
                )
                doc_code(code: banner, lang: None)
                <details class="note note-info" open="">
                    <summary class="note-summary">
                        <span class="note-icon" aria-hidden="true"></span>
                        <span class="note-label">"Info"</span>
                        <span class="note-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="note-body">
                        <p>
                            "On the first run it seeds a control-plane admin, "
                            <code>"dev@local.host"</code>
                            ", and prints its password and API key once. Pass "
                            <code>"--reseed"</code>
                            " to rotate them."
                        </p>
                    </div>
                </details>
            </section>

            <section>
                section_heading(id: "connect-an-agent", title: "Connect an agent")
                <p>
                    "Register the Admin Model Context Protocol (MCP) server with your operator client. "
                    <code>"charter mcp"</code>
                    " runs over stdio for a client that launches it."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: mcp.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: mcp.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: mcp_docker, lang: Some("sh"))
                )
                <p>
                    "For Claude Desktop, add this to "
                    <code>"claude_desktop_config.json"</code>
                    ":"
                </p>
                doc_code(code: mcp_desktop, lang: Some("json"))
                <p>
                    "Paste a prompt like this into the client and let the agent build the API with Admin MCP tools. The "
                    <a href="/docs/mcp/">"MCP"</a>
                    " page lists every tool."
                </p>
                doc_code(code: example_prompt, lang: None)
            </section>

            <section>
                section_heading(id: "view-the-api", title: "View the API")
                <p>
                    "Open the live docs and OpenAPI document while "
                    <code>"charter dev"</code>
                    " is running:"
                </p>
                <ul>
                    <li>
                        <a href="http://localhost:3000/docs">"http://localhost:3000/docs"</a>
                        " — try-it forms for your resources"
                    </li>
                    <li>
                        <a href="http://localhost:3000/openapi.json">"http://localhost:3000/openapi.json"</a>
                        " — the OpenAPI specification ("
                        <a href="http://localhost:3000/openapi.yaml">"YAML"</a>
                        " too)"
                    </li>
                </ul>
                <p>
                    "See "
                    <a href="/docs/openapi/">"OpenAPI"</a>
                    " for import into other tools."
                </p>
            </section>

            <section>
                section_heading(id: "review-and-commit", title: "Review and commit")
                <p>
                    "While "
                    <code>"charter dev"</code>
                    " is running, it keeps "
                    <code>"charter.toml"</code>
                    " and the database in step. The file is created when it is missing. Changes from MCP, the CLI, or the HTTP API are written back into it."
                </p>
                <p>
                    "Open "
                    <code>"charter.toml"</code>
                    ", check the resources, fields, and permissions the agent added, then commit it with the rest of the project. That file is the API definition your repository needs."
                </p>
                <p>
                    "More on the format: "
                    <a href="/docs/config-file/">"Config file"</a>
                    "."
                </p>
            </section>

            <a href="/docs/config-file/" class="next">
                <span>
                    <span class="kicker">"Next"</span>
                    <span class="title">"Config file"</span>
                </span>
                <span class="arrow" aria-hidden="true">"→"</span>
            </a>

            <script src=(INSTALL_METHOD_JS) defer=""></script>
        </article>
    })
}
