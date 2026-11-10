//! Install-method tabs: script, Homebrew, or container. Cookie selects the
//! active panel on Install and Quickstart.

use crate::docs::highlight::{self, Token};
use crate::site::CHARTER_RELEASE;
use topcoat::{
    Result,
    context::Cx,
    router::request::headers,
    view::{Child, View, component, view},
};

/// Cookie that stores the visitor's preferred install channel.
pub const COOKIE_NAME: &str = "charter_install";

/// One year, matching the client script's `Max-Age`.
#[allow(dead_code)] // Mirrored in assets/install-method.js; kept for tests and docs.
pub const COOKIE_MAX_AGE_SECS: u32 = 31_536_000;

/// Install channel shown in the tablist and persisted in [`COOKIE_NAME`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstallMethod {
    #[default]
    Script,
    Brew,
    Container,
}

impl InstallMethod {
    /// Cookie / `data-install-method` value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Brew => "brew",
            Self::Container => "container",
        }
    }

    /// Visible tab label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Script => "Install script",
            Self::Brew => "Homebrew",
            Self::Container => "Container",
        }
    }

    /// Parse a cookie or query value; unknown strings are rejected.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "script" => Some(Self::Script),
            "brew" => Some(Self::Brew),
            "container" => Some(Self::Container),
            _ => None,
        }
    }

    pub const ALL: [Self; 3] = [Self::Script, Self::Brew, Self::Container];
}

/// Read [`COOKIE_NAME`] from the request `Cookie` header. Defaults to script.
pub fn read_from_request(cx: &Cx) -> InstallMethod {
    headers(cx)
        .get("cookie")
        .and_then(|value| value.to_str().ok())
        .and_then(method_from_cookie_header)
        .unwrap_or_default()
}

/// Pull `charter_install=…` out of a raw `Cookie` header value.
pub fn method_from_cookie_header(header: &str) -> Option<InstallMethod> {
    for part in header.split(';') {
        let part = part.trim();
        let Some(value) = part.strip_prefix(COOKIE_NAME) else {
            continue;
        };
        let Some(value) = value.strip_prefix('=') else {
            continue;
        };
        if let Some(method) = InstallMethod::parse(value) {
            return Some(method);
        }
    }
    None
}

pub fn curl_latest() -> &'static str {
    "curl -fsSL https://charterapp.dev/install.sh | sh"
}

pub fn curl_pin() -> String {
    format!("curl -fsSL https://charterapp.dev/install.sh | CHARTER_VERSION={CHARTER_RELEASE} sh")
}

pub fn brew_install() -> &'static str {
    "brew install --cask snaapi/charter/charter"
}

pub fn docker_pull() -> String {
    format!("docker pull ghcr.io/snaapi/charter:{CHARTER_RELEASE}")
}

pub fn docker_image() -> String {
    format!("ghcr.io/snaapi/charter:{CHARTER_RELEASE}")
}

pub fn docker_version() -> String {
    format!("docker run --rm {} --version", docker_image())
}

/// Bind-mount flags plus host uid so distroless `nonroot` can write into `$PWD`.
fn docker_work_prefix() -> &'static str {
    "--user \"$(id -u):$(id -g)\" -v \"$PWD\":/work -w /work"
}

pub fn docker_setup() -> String {
    format!(
        "docker run --rm {} {} setup --yes",
        docker_work_prefix(),
        docker_image()
    )
}

pub fn docker_dev() -> String {
    // `charter dev` defaults to 127.0.0.1; Docker publishes the container's
    // external interface, so bind all interfaces. Setup's `.env` supplies
    // COOKIE_SIGNING_KEY, which non-loopback binds require.
    format!(
        "docker run --rm -it {} -p 3000:3000 {} dev --host 0.0.0.0",
        docker_work_prefix(),
        docker_image()
    )
}

pub fn docker_mcp() -> String {
    format!(
        "docker run --rm -i {} {} --env-file .env mcp",
        docker_work_prefix(),
        docker_image()
    )
}

pub fn compose_up() -> &'static str {
    "docker compose up -d"
}

/// Install-method tabs plus the script / Homebrew / container install commands.
/// Shared by Install and Quickstart so both pages stay in sync.
#[component]
pub async fn install_commands(cx: &Cx, selected: InstallMethod) -> Result<impl View> {
    let pin = curl_pin();
    let pull = docker_pull();
    Ok(view! {
        install_method_tabs(selected: selected)

        install_panel(method: InstallMethod::Script, selected: selected, primary: true,
            <p>
                "The script picks the build for your platform, checks it against the release's "
                <code>"SHA256SUMS"</code>
                " and installs it to "
                <code>"~/.local/bin"</code>
                "."
            </p>
            doc_code(code: curl_latest().to_owned(), lang: Some("sh"))
            <p>
                "Pin a version with "
                <code>"CHARTER_VERSION"</code>
                ", or change the target directory with "
                <code>"CHARTER_INSTALL_DIR"</code>
                "."
            </p>
            doc_code(code: pin, lang: Some("sh"))
        )

        install_panel(method: InstallMethod::Brew, selected: selected, primary: true,
            doc_code(code: brew_install().to_owned(), lang: Some("sh"))
        )

        install_panel(method: InstallMethod::Container, selected: selected, primary: true,
            <p>
                "Prereleases are published under their exact version. "
                <code>"latest"</code>
                " only moves for stable releases."
            </p>
            doc_code(code: pull, lang: Some("sh"))
        )
    })
}

/// Tablist for the three install channels. Pair with [`install_panel`] regions.
#[component]
pub async fn install_method_tabs(cx: &Cx, selected: InstallMethod) -> Result<impl View> {
    Ok(view! {
        <div class="install-tabs" data-install-tabs="">
            <div role="tablist" aria-label="Install method" class="install-tablist">
                for method in InstallMethod::ALL {
                    tab_button(method: method, selected: selected)
                }
            </div>
        </div>
    })
}

#[component]
async fn tab_button(cx: &Cx, method: InstallMethod, selected: InstallMethod) -> Result<impl View> {
    let is_selected = method == selected;
    let id = format!("install-tab-{}", method.as_str());
    let controls = format!("install-panel-{}", method.as_str());
    let value = method.as_str();
    let label = method.label();
    let selected_str = if is_selected { "true" } else { "false" };
    let tabindex = if is_selected { "0" } else { "-1" };
    Ok(view! {
        <button
            type="button"
            role="tab"
            class="install-tab"
            id=(id.as_str())
            aria-controls=(controls.as_str())
            aria-selected=(selected_str)
            tabindex=(tabindex)
            data-install-method=(value)
        >(label)</button>
    })
}

/// A method panel. When `primary` is true, the panel id matches the tab's
/// `aria-controls` (one primary panel set per page).
#[component]
pub async fn install_panel(
    cx: &Cx,
    method: InstallMethod,
    selected: InstallMethod,
    primary: bool,
    child: Child<'_>,
) -> Result<impl View> {
    let is_selected = method == selected;
    let value = method.as_str();
    let id = format!("install-panel-{}", method.as_str());
    let labelled_by = format!("install-tab-{}", method.as_str());
    Ok(view! {
        <div
            role="tabpanel"
            class="install-panel"
            data-install-panel=""
            data-install-method=(value)
            if primary { id=(id.as_str()) }
            aria-labelledby=(labelled_by.as_str())
            if !is_selected { hidden="" }
        >
            (child)
        </div>
    })
}

/// Code fence styled like docs markdown. Pass a fence language (`sh`, `json`,
/// …) for highlighting, or `None` for plain mono text.
#[component]
pub async fn doc_code(cx: &Cx, code: String, lang: Option<&'static str>) -> Result<impl View> {
    let tokens = highlight::tokens(lang, &code);
    Ok(view! {
        <pre class="doc-code" tabindex="0"><code>
            doc_code_tokens(tokens: tokens)
        </code></pre>
    })
}

#[component]
async fn doc_code_tokens(cx: &Cx, tokens: Vec<Token>) -> Result<impl View> {
    Ok(view! {
        for token in tokens {
            match token.class {
                Some(class) => { <span class=(class)>(token.text)</span> }
                None => { (token.text) }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_methods() {
        assert_eq!(InstallMethod::parse("script"), Some(InstallMethod::Script));
        assert_eq!(InstallMethod::parse("brew"), Some(InstallMethod::Brew));
        assert_eq!(
            InstallMethod::parse("container"),
            Some(InstallMethod::Container)
        );
        assert_eq!(InstallMethod::parse("npm"), None);
        assert_eq!(InstallMethod::parse(""), None);
    }

    #[test]
    fn default_is_script() {
        assert_eq!(InstallMethod::default(), InstallMethod::Script);
    }

    #[test]
    fn reads_cookie_from_header() {
        assert_eq!(
            method_from_cookie_header("charter_install=brew"),
            Some(InstallMethod::Brew)
        );
        assert_eq!(
            method_from_cookie_header("a=1; charter_install=container; b=2"),
            Some(InstallMethod::Container)
        );
        assert_eq!(method_from_cookie_header("charter_install=nope"), None);
        assert_eq!(method_from_cookie_header("other=script"), None);
    }

    #[test]
    fn snippets_use_release_constant() {
        assert!(curl_pin().contains(CHARTER_RELEASE));
        assert!(docker_pull().contains(CHARTER_RELEASE));
        assert!(docker_setup().contains(CHARTER_RELEASE));
        assert!(docker_dev().contains(CHARTER_RELEASE));
        assert!(docker_mcp().contains(CHARTER_RELEASE));
    }

    #[test]
    fn container_work_runs_as_host_user() {
        let prefix = "--user \"$(id -u):$(id -g)\"";
        for snippet in [docker_setup(), docker_dev(), docker_mcp()] {
            assert!(snippet.contains(prefix), "expected host uid in {snippet}");
        }
    }

    #[test]
    fn container_mcp_loads_project_env() {
        assert!(docker_mcp().contains("--env-file .env mcp"));
    }

    #[test]
    fn container_dev_binds_all_interfaces() {
        let snippet = docker_dev();
        assert!(snippet.contains("dev --host 0.0.0.0"));
        assert!(snippet.contains("-p 3000:3000"));
    }

    #[test]
    fn cookie_name_matches_plan() {
        assert_eq!(COOKIE_NAME, "charter_install");
        assert_eq!(COOKIE_MAX_AGE_SECS, 31_536_000);
    }
}
