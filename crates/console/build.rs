fn main() {
    stage_icons();
    compile_css();
}

#[allow(clippy::panic)]
fn stage_icons() {
    topcoat::icon::iconify::BuildConfig::new()
        .icon_set("lucide")
        .stage()
        .unwrap_or_else(|err| panic!("stage lucide icons: {err}"));
}

#[allow(clippy::panic)]
fn compile_css() {
    topcoat::tailwind::BuildConfig::new()
        .input("styles.css")
        .render()
        .unwrap_or_else(|err| panic!("compile console stylesheet: {err}"));
}
