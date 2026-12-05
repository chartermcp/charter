use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{Attributes, Child, View, attributes, class, component, view};

use super::field::field;

/// A field with the label in a fixed column and the control beside it.
///
/// [`super::field::FieldOrientation::Horizontal`] stretches the label with
/// `flex-1`. This grid keeps the label at 13rem so the control stays flexible.
#[component]
pub async fn field_row(cx: &Cx, #[default] mut attrs: Attributes, #[default] child: Child<'_>) -> Result<impl View> {
    let extra = attrs.remove("class");
    Ok(view! {
        field(
            attrs: attributes! {
                class=(class!("docs-field-row", extra))
                (attrs)
            },
            (child)
        )
    })
}
