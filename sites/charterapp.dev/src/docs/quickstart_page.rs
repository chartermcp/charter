//! Quickstart with install-method panels (PATH vs docker run).

use crate::assets::INSTALL_METHOD_JS;
use crate::install_method::{
    InstallMethod, doc_code, docker_dev, docker_import, docker_import_apply, docker_mcp,
    docker_setup, install_method_tabs, install_panel, read_from_request,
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
    let run = "charter dev".to_owned();
    let run_docker = docker_dev();
    let banner = format!(
        "  Charter v{CHARTER_RELEASE} (dev)\n    ✓ REST      http://localhost:3000/v1\n    ✓ OpenAPI   http://localhost:3000/openapi.json\n    ✓ Docs      http://localhost:3000/docs\n    ✓ LLMs      http://localhost:3000/llms.txt\n    ✓ MCP       http://localhost:3000/mcp\n    ✓ MCP API   http://localhost:3000/v1/mcp\n    ✓ Worker    queues: default, imports, webhooks"
    );
    let import = "charter import config --path charter.toml\ncharter import config --path charter.toml --apply".to_owned();
    let import_docker = format!("{}\n{}", docker_import(), docker_import_apply());
    let curl = "curl -H \"authorization: Bearer $CHARTER_KEY\" http://localhost:3000/v1/properties"
        .to_owned();
    let mcp = "claude mcp add acme-api -- charter mcp\ncodex mcp add acme-api -- charter mcp\ngemini mcp add -s project acme-api -- charter mcp"
        .to_owned();
    let mcp_cmd = docker_mcp();
    let mcp_docker = format!(
        "claude mcp add acme-api -- {mcp_cmd}\ncodex mcp add acme-api -- {mcp_cmd}\ngemini mcp add -s project acme-api -- {mcp_cmd}"
    );

    Ok(view! {
        <article class="article">
            <span class="eyebrow">"Get started"</span>
            <h1>"Quickstart"</h1>
            <p class="lead">"Set up a project, run "<code>"charter dev"</code>", apply "<code>"charter.toml"</code>", and connect an operator agent with "<code>"charter mcp"</code>"."</p>

            install_method_tabs(selected: selected)
            <p
                class="install-method-lead"
                data-install-lead=""
                data-install-method="container"
                if selected != InstallMethod::Container { hidden="" }
            >
                "These commands run through the container image as your host user, with the project directory mounted at "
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
                <h2>"Set up a project"</h2>
                <p>
                    <code>"charter setup"</code>
                    " writes a "
                    <code>".env"</code>
                    " (Compose Postgres URL, signing key, MCP role), a "
                    <code>".gitignore"</code>
                    ", and a "
                    <code>"compose.yaml"</code>
                    " with Postgres. "
                    <code>"charter dev"</code>
                    " starts that Postgres service when it is not already up. It is safe to re-run. It skips any file that already exists unless you pass "
                    <code>"--force"</code>
                    "."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: true,
                    doc_code(code: setup.clone())
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: true,
                    doc_code(code: setup.clone())
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: true,
                    doc_code(code: setup_docker)
                )
                <p>
                    "If it finds Claude Code, Codex or Gemini CLI on your "
                    <code>"PATH"</code>
                    ", it prints the command that registers Charter with that agent."
                </p>
            </section>

            <section>
                <h2>"Run it"</h2>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: run.clone())
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: run.clone())
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: run_docker)
                )
                doc_code(code: banner)
                <details class="note note-info" open="">
                    <summary class="note-summary">
                        <span class="note-icon" aria-hidden="true"></span>
                        <span class="note-label">"Info"</span>
                        <span class="note-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="note-body">
                        <p>
                            "On the first run it also seeds a control-plane admin, "
                            <code>"dev@local.host"</code>
                            ", and prints its password and API key once. Pass "
                            <code>"--reseed"</code>
                            " to rotate them."
                        </p>
                    </div>
                </details>
            </section>

            <section>
                <h2>"Load a config"</h2>
                <p>
                    "Describe your resources, fields and permissions in a TOML file, then import it. Without "
                    <code>"--apply"</code>
                    " the import is a dry run that only reports what would change."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: import.clone())
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: import.clone())
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: import_docker)
                )
            </section>

            <section>
                <h2>"Make a request"</h2>
                <p>
                    "Use the API key "
                    <code>"charter dev"</code>
                    " printed. Records are served as JSON:API under "
                    <code>"/v1/{resource}"</code>
                    ", and the key's role needs a "
                    <code>"read"</code>
                    " permission on the resource."
                </p>
                doc_code(code: curl)
            </section>

            <section>
                <h2>"Connect an agent"</h2>
                <p>
                    <code>"charter mcp"</code>
                    " runs the MCP server over stdio for a client that launches it. Register it with your agent:"
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: mcp.clone())
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: mcp.clone())
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: mcp_docker)
                )
                <p>
                    "Then ask the agent to design your API. The "
                    <a href="/docs/mcp/">"MCP"</a>
                    " page lists the tools it gets."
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
