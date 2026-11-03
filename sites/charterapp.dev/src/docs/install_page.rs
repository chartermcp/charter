//! Install docs page with method tabs (script / brew / container).

use crate::assets::INSTALL_METHOD_JS;
use crate::install_method::{
    InstallMethod, brew_install, curl_latest, curl_pin, doc_code, docker_pull, docker_version,
    install_method_tabs, install_panel, read_from_request,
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
    let pin = curl_pin();
    let pull = docker_pull();
    let version_cli = "charter --version".to_owned();
    let version_docker = docker_version();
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
                <h2>"Install"</h2>
                install_method_tabs(selected: selected)

                install_panel(method: InstallMethod::Script, selected: selected, primary: true,
                    <p>
                        "The script picks the build for your platform, checks it against the release's "
                        <code>"SHA256SUMS"</code>
                        " and installs it to "
                        <code>"~/.local/bin"</code>
                        "."
                    </p>
                    doc_code(code: curl_latest().to_owned())
                    <p>
                        "Pin a version with "
                        <code>"CHARTER_VERSION"</code>
                        ", or change the target directory with "
                        <code>"CHARTER_INSTALL_DIR"</code>
                        "."
                    </p>
                    doc_code(code: pin)
                )

                install_panel(method: InstallMethod::Brew, selected: selected, primary: true,
                    doc_code(code: brew_install().to_owned())
                )

                install_panel(method: InstallMethod::Container, selected: selected, primary: true,
                    <p>
                        "Prereleases are published under their exact version. "
                        <code>"latest"</code>
                        " only moves for stable releases."
                    </p>
                    doc_code(code: pull)
                )
            </section>

            <section>
                <h2>"Platforms"</h2>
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
                <h2>"Verify"</h2>
                <p>
                    "Each release's tarballs and "
                    <code>"SHA256SUMS"</code>
                    " are published at "
                    <a href=(downloads.as_str())>(downloads.as_str())</a>
                    ", and the install script checks the download against them. Check the install with:"
                </p>
                install_panel(method: InstallMethod::Script, selected: selected, primary: false,
                    doc_code(code: version_cli.clone())
                )
                install_panel(method: InstallMethod::Brew, selected: selected, primary: false,
                    doc_code(code: version_cli.clone())
                )
                install_panel(method: InstallMethod::Container, selected: selected, primary: false,
                    doc_code(code: version_docker)
                )
            </section>

            <section>
                <h2>"Alpha status"</h2>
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
