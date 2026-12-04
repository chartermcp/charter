use topcoat::asset::{Asset, asset};
use topcoat::font::{Font, font};

pub const STYLES: Asset = asset!("assets/styles.css", content_type: "text/css");
pub const INSTALL_METHOD_JS: Asset =
    asset!("assets/install-method.js", content_type: "text/javascript");
pub const MARK_ON_DARK: Asset = asset!("assets/brand/charter-mark-on-dark.svg");
pub const MARK_ON_LIGHT: Asset = asset!("assets/brand/charter-mark-on-light.svg");
pub const FAVICON_SVG: Asset = asset!("assets/favicon.svg");
pub const FAVICON_16: Asset = asset!("assets/favicon-16x16.png");
pub const FAVICON_32: Asset = asset!("assets/favicon-32x32.png");
pub const APPLE_TOUCH: Asset = asset!("assets/apple-touch-icon.png");
pub const WEB_MANIFEST: Asset =
    asset!("assets/site.webmanifest", content_type: "application/manifest+json");

pub const GEIST: Font = font! {
    "Geist",
    @font-face {
        src: url(asset!("assets/fonts/geist-latin-400-normal.woff2")) format("woff2");
        font-weight: 400;
        font-style: normal;
        font-display: swap;
    }
    @font-face {
        src: url(asset!("assets/fonts/geist-latin-500-normal.woff2")) format("woff2");
        font-weight: 500;
        font-style: normal;
        font-display: swap;
    }
    @font-face {
        src: url(asset!("assets/fonts/geist-latin-600-normal.woff2")) format("woff2");
        font-weight: 600;
        font-style: normal;
        font-display: swap;
    }
};

pub const GEIST_MONO: Font = font! {
    "Geist Mono",
    @font-face {
        src: url(asset!("assets/fonts/geist-mono-latin-400-normal.woff2")) format("woff2");
        font-weight: 400;
        font-style: normal;
        font-display: swap;
    }
    @font-face {
        src: url(asset!("assets/fonts/geist-mono-latin-500-normal.woff2")) format("woff2");
        font-weight: 500;
        font-style: normal;
        font-display: swap;
    }
};
