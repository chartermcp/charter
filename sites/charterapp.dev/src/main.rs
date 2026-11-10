//! Charter marketing site + docs — Topcoat SSR for Cloudflare Containers.

// Topcoat's nested view types outgrow the default limit of 128 when the
// compiler checks a docs page's view is `Send`.
#![recursion_limit = "256"]

mod assets;
mod changelog;
mod docs;
mod home;
mod install_method;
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

#[tokio::main]
async fn main() {
    if std::env::var_os("PORT").is_none() {
        unsafe {
            std::env::set_var("PORT", "8080");
        }
    }
    if std::env::var_os("HOST").is_none() {
        unsafe {
            std::env::set_var("HOST", "0.0.0.0");
        }
    }

    let mut builder = module_router!().discover();
    if let Ok(assets) = AssetBundle::load() {
        builder = builder.assets(assets);
    }

    topcoat::start(builder.build())
        .await
        .expect("topcoat server failed");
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
