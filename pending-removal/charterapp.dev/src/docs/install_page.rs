//! Install docs page with method tabs (script / brew / container).

use super::article::section_heading;
use crate::assets::INSTALL_METHOD_JS;
use crate::install_method::{
    InstallMethod, doc_code, docker_pull, docker_version, install_commands, install_panel,
    read_from_request,
};
use crate::site::CHARTER_RELEASE;
use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, view},
};

#[page("/docs/install/")]
pub async fn install(cx: &Cx) -> Result<impl View> {
    let selected = read_from_request(cx);
    let version_cli = "charter --version".to_owned();
    let version_docker = docker_version();
    let upgrade_script = format!("charter upgrade\ncharter upgrade {CHARTER_RELEASE}");
    let upgrade_brew = "brew upgrade --cask charter".to_owned();
    let upgrade_docker = docker_pull();
    let alpha = format!(
        "{CHARTER_RELEASE} is the first public alpha. The config format, the REST and MCP surfaces and the CLI may still change before 1.0.0."
    );
    let downloads = format!("https://downloads.charterapp.dev/v{CHARTER_RELEASE}/");

    Ok(view! {
        <article class="article">
            <span class="eyebrow">"Get started"</span>
            <h1>"Install"</h1>
            <p class="lead">"Install the Charter runtime: a static binary for Linux and macOS, or the container image."</p>

            <section>
                section_heading(id: "install", title: "Install")
                install_commands(selected: selected)
            </section>

            <section>
                section_heading(id: "platforms", title: "Platforms")
                <ul>
                    <li>"Linux x86_64 and aarch64, statically linked against musl"</li>
                    <li>"macOS Apple silicon and Intel"</li>
                </ul>
                <details class="note note-info" open="">
                    <summary class="note-summary">
                        <span class="note-icon" aria-hidden="true"></span>
                        <span class="note-label">"Info"</span>
                        <span class="note-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="note-body">
                        <p>"There is no Windows build yet."</p>
                    </div>
                </details>
            </section>

            <section>
                section_heading(id: "verify", title: "Verify")
                <p>
                    "Each release's tarballs and "
                    <code>"SHA256SUMS"</code>
                    " are published at "
                    <a href=(downloads.as_str())>(downloads.as_str())</a>
                    ", and the install script checks the download against them. Check the install with:"
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: version_cli.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: version_cli.clone(), lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: version_docker, lang: Some("sh"))
                )
            </section>

            <section>
                section_heading(id: "upgrade", title: "Upgrade")
                <p>
                    "Upgrade a binary install in place. With no version, Charter reads "
                    <code>"latest.json"</code>
                    " and installs that release when it is newer than the one you are running. Pass a version to install that release instead."
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: upgrade_script, lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: upgrade_brew, lang: Some("sh"))
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: upgrade_docker, lang: Some("sh"))
                )
                <p>
                    "A script install picks the Linux or macOS archive for this machine and checks "
                    <code>"SHA256SUMS"</code>
                    " before it replaces the binary. Homebrew and container installs stay on those tools."
                </p>
            </section>

            <section>
                section_heading(id: "alpha-status", title: "Alpha status")
                <details class="note note-warning" open="">
                    <summary class="note-summary">
                        <span class="note-icon" aria-hidden="true"></span>
                        <span class="note-label">"Warning"</span>
                        <span class="note-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="note-body">
                        <p>(alpha)</p>
                    </div>
                </details>
            </section>

            <a href="/docs/requirements/" class="next">
                <span>
                    <span class="kicker">"Next"</span>
                    <span class="title">"Requirements"</span>
                </span>
                <span class="arrow" aria-hidden="true">"→"</span>
            </a>

            <script src=(INSTALL_METHOD_JS) defer=""></script>
        </article>
    })
}
