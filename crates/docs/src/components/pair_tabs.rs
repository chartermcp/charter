use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{Event, signal};
use topcoat::view::{Child, View, attributes, component, view};

use super::tabs::{tabs, tabs_content, tabs_list, tabs_trigger};

/// Two panels with triggers that switch which one is visible.
///
/// The triggers are links. A click prevents navigation and shows the selected panel.
#[component]
pub async fn pair_tabs(
    cx: &Cx,
    first_label: &str,
    second_label: &str,
    /// When true, the first panel is visible before a click.
    #[default(true)]
    prefer_first: bool,
    #[into] first: Child<'_>,
    #[into] second: Child<'_>,
) -> Result<impl View> {
    let first_on = signal(cx, move || prefer_first);
    let second_on = signal(cx, move || !prefer_first);
    Ok(view! {
        tabs(
            tabs_list(
                tabs_trigger(
                    active: $(first_on.get()),
                    attrs: attributes! {
                        href="#"
                        @click=$(|event: Event| {
                            event.prevent_default();
                            first_on.set(true);
                            second_on.set(false);
                        })
                    },
                    (first_label)
                )
                tabs_trigger(
                    active: $(second_on.get()),
                    attrs: attributes! {
                        href="#"
                        @click=$(|event: Event| {
                            event.prevent_default();
                            first_on.set(false);
                            second_on.set(true);
                        })
                    },
                    (second_label)
                )
            )
            tabs_content(
                attrs: attributes! { :hidden=$(second_on.get()) },
                (first)
            )
            tabs_content(
                attrs: attributes! { :hidden=$(first_on.get()) },
                (second)
            )
        )
    })
}
