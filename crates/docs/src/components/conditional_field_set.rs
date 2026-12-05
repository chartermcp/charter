use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::Expr;
use topcoat::view::{Attributes, Child, View, attributes, component, view};

use super::field::field_set;

/// A fieldset that hides and disables together.
///
/// A hidden control stays in `form.elements`. Disabling the fieldset keeps
/// those keys out of the submit set.
#[component]
pub async fn conditional_field_set(
    cx: &Cx,
    /// When true, the set is hidden and its controls are disabled.
    hidden: Expr<bool>,
    #[default] mut attrs: Attributes,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let extra = attrs.remove("class");
    Ok(view! {
        field_set(
            attrs: attributes! {
                class=(extra)
                :hidden=$(hidden)
                :disabled=$(hidden)
                (attrs)
            },
            (child)
        )
    })
}
