use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{Attributes, Child, View, class, component, view};

/// A bordered, scrollable block of preformatted text.
///
/// Classes are appended to the `<pre>`. Other attributes are forwarded to the
/// inner `<code>`.
#[component]
pub async fn code(cx: &Cx, #[default] mut attrs: Attributes, #[default] child: Child<'_>) -> Result<impl View> {
    let pre_class = attrs.remove("class");
    Ok(view! {
        <pre class=(class!("docs-code", pre_class))>
            <code (attrs)>(child)</code>
        </pre>
    })
}
