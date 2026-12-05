use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{Attributes, Child, View, attributes, class, component, view};

use super::field::{FieldLegendVariant, field_legend, field_set};

/// A bordered fieldset with a legend, for one section of a form.
#[component]
pub async fn section_field_set(
    cx: &Cx,
    legend: &str,
    #[default] mut attrs: Attributes,
    #[default] child: Child<'_>,
) -> Result<impl View> {
    let extra = attrs.remove("class");
    Ok(view! {
        field_set(
            attrs: attributes! {
                class=(class!("docs-fieldset", extra))
                (attrs)
            },
            field_legend((legend))
            <div class="flex flex-col gap-4">(child)</div>
        )
    })
}

/// A label-sized legend above a stack of controls.
#[component]
pub async fn labeled_fields(cx: &Cx, legend: &str, #[default] child: Child<'_>) -> Result<impl View> {
    Ok(view! {
        field_legend(
            variant: FieldLegendVariant::Label,
            (legend)
        )
        <div class="flex flex-col gap-3">(child)</div>
    })
}
