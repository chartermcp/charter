pub(crate) mod article;
pub(crate) mod md;
mod nav;
mod pages;

// Keep handlers/layouts linked for `discover` / inventory registration.
#[allow(unused_imports)]
pub use article::docs_layout;
#[allow(unused_imports)]
pub use pages::*;
