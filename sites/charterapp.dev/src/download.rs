use crate::site::DOWNLOAD_HREF;
use topcoat::{
    Result,
    router::page,
    view::{View, view},
};

#[page("/download/")]
pub async fn page() -> Result<impl View> {
    // Simple shared Download target. No invented install commands.
    let _ = DOWNLOAD_HREF;
    Ok(view! {
        <main>
            <div class="wrap download-page">
                <h1>"Download"</h1>
                <p>"Charter downloads will be published here with the first release."</p>
                <p>
                    <a href="/docs/">"Read the docs"</a>
                    " while you wait, or check the "
                    <a href="/changelog/">"changelog"</a>"."
                </p>
            </div>
        </main>
    })
}
