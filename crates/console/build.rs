include!("../icon_stage.rs");

fn main() {
    stage_icons();
    compile_css();
}

#[allow(clippy::panic)]
fn compile_css() {
    topcoat::tailwind::BuildConfig::new()
        .input("styles.css")
        .render()
        .unwrap_or_else(|err| panic!("compile console stylesheet: {err}"));
}
