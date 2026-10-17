use crate::site::CHARTER_RELEASE;
use topcoat::{
    Result,
    router::page,
    view::{View, view},
};

#[page("/download/")]
pub async fn page() -> Result<impl View> {
    Ok(view! {
        <main>
            <div class="wrap download-page">
                <a href="/changelog/" class="release-pill">
                    <span class="release-pill-stage">"Alpha"</span>
                    (format!("v{CHARTER_RELEASE}"))
                </a>
                <h1>"Download"</h1>
                <p>
                    "Charter is one static binary for Linux and macOS. This is an alpha, so the config format, the REST and MCP surfaces and the CLI may still change before 1.0.0."
                </p>

                <h2>"Install script"</h2>
                <p>"Installs to "<code>"~/.local/bin"</code>" and checks the download against "<code>"SHA256SUMS"</code>"."</p>
                <pre class="doc-code" tabindex="0"><code>"curl -fsSL https://charterapp.dev/install.sh | sh"</code></pre>
                <p>"Pin a version with "<code>"CHARTER_VERSION"</code>":"</p>
                <pre class="doc-code" tabindex="0"><code>(format!("curl -fsSL https://charterapp.dev/install.sh | CHARTER_VERSION={CHARTER_RELEASE} sh"))</code></pre>

                <h2>"Homebrew"</h2>
                <pre class="doc-code" tabindex="0"><code>"brew install --cask snaapi/charter/charter"</code></pre>

                <h2>"Container image"</h2>
                <pre class="doc-code" tabindex="0"><code>(format!("docker pull ghcr.io/snaapi/charter:{CHARTER_RELEASE}"))</code></pre>
                <p>"Prereleases are published under their exact version only. "<code>"latest"</code>" is reserved for stable releases."</p>

                <h2>"Platforms"</h2>
                <ul>
                    <li>"Linux x86_64 and aarch64 (static, musl)"</li>
                    <li>"macOS Apple silicon and Intel"</li>
                </ul>
                <p>
                    "Tarballs and their "<code>"SHA256SUMS"</code>" are published at "
                    <code>(format!("https://downloads.charterapp.dev/v{CHARTER_RELEASE}/"))</code>
                    ", named "<code>(format!("charter-{CHARTER_RELEASE}-<target>.tar.gz"))</code>"."
                </p>
                <p>
                    "Next, follow the "<a href="/docs/quickstart/">"quickstart"</a>" or see what changed in the "<a href="/changelog/">"changelog"</a>"."
                </p>
            </div>
        </main>
    })
}
