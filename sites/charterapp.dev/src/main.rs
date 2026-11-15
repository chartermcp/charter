//! Charter marketing site + docs — Topcoat SSR on Laravel Cloud.

// Topcoat's nested view types outgrow the default limit of 128 when the
// compiler checks a docs page's view is `Send`.
#![recursion_limit = "256"]

mod assets;
mod changelog;
mod docs;
mod home;
mod install_method;
mod install_sh;
mod layout;
mod meta;
mod not_found;
mod pricing;
mod site;

use topcoat::{
    Result,
    asset::{AssetBundle, RouterBuilderAssetExt},
    context::Cx,
    router::{RouterBuilderDiscoverExt, module_router, route},
};

/// Laravel Cloud's proxy connects over IPv6, so an unset `HOST` binds `::`.
/// That also accepts IPv4. An unset `PORT` stays 8080 for local runs. Cloud
/// sets `PORT` itself (3000 unless the environment changes it).
fn prepare_listener_env() {
    if std::env::var_os("PORT").is_none() {
        // Safety: the main thread has not spawned workers yet.
        unsafe {
            std::env::set_var("PORT", "8080");
        }
    }
    if std::env::var_os("HOST").is_none() {
        // Safety: the main thread has not spawned workers yet.
        unsafe {
            std::env::set_var("HOST", "::");
        }
    }
}

fn stderr_line(line: impl std::fmt::Display) {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}");
}

/// Bundle next to the binary (`topcoat dev` / `just site-build`), or
/// `dist/assets` from `scripts/cloud-build.sh` on Laravel Cloud. Cloud copies
/// only the executable to `/var/www/bin` and leaves `target/` out of the image.
fn load_assets() -> std::io::Result<AssetBundle> {
    match AssetBundle::load() {
        Ok(bundle) => Ok(bundle),
        Err(beside_binary) => match AssetBundle::load_dir("dist/assets") {
            Ok(bundle) => Ok(bundle),
            Err(dist) => {
                stderr_line(format!(
                    "charter-site: no asset bundle beside the binary ({beside_binary}) or in dist/assets ({dist})"
                ));
                stderr_line(
                    "charter-site: run `topcoat asset bundle` for a local binary, or `bash scripts/cloud-build.sh` before deploy",
                );
                Err(dist)
            }
        },
    }
}

#[tokio::main]
async fn main() {
    prepare_listener_env();

    let mut builder = module_router!().discover();
    match load_assets() {
        Ok(assets) => builder = builder.assets(assets),
        Err(_) => std::process::exit(1),
    }

    if let Err(err) = topcoat::start(builder.build()).await {
        stderr_line(format!("charter-site: {err}"));
        std::process::exit(1);
    }
}

#[route(GET "/health")]
async fn health(cx: &Cx) -> Result<&'static str> {
    Ok("ok")
}

#[route(GET "/icon-192.png")]
async fn icon_192(cx: &Cx) -> Result<([(&'static str, &'static str); 2], &'static [u8])> {
    Ok((
        [
            ("content-type", "image/png"),
            ("cache-control", "public, max-age=604800"),
        ],
        include_bytes!("../assets/favicon-192.png"),
    ))
}

#[route(GET "/icon-512.png")]
async fn icon_512(cx: &Cx) -> Result<([(&'static str, &'static str); 2], &'static [u8])> {
    Ok((
        [
            ("content-type", "image/png"),
            ("cache-control", "public, max-age=604800"),
        ],
        include_bytes!("../assets/favicon-512x512.png"),
    ))
}

#[route(GET "/og.png")]
async fn og_png(cx: &Cx) -> Result<([(&'static str, &'static str); 2], &'static [u8])> {
    Ok((
        [
            ("content-type", "image/png"),
            ("cache-control", "public, max-age=604800"),
        ],
        include_bytes!("../assets/og.png"),
    ))
}
