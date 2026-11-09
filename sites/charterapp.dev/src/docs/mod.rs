pub(crate) mod article;
pub(crate) mod highlight;
mod install_page;
pub(crate) mod md;
mod nav;
mod pages;
mod quickstart_page;

// Keep handlers/layouts linked for `discover` / inventory registration.
#[allow(unused_imports)]
pub use article::docs_layout;
#[allow(unused_imports)]
pub use install_page::*;
#[allow(unused_imports)]
pub use pages::*;
#[allow(unused_imports)]
pub use quickstart_page::*;
