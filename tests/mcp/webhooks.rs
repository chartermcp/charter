use app::models::Webhook;
use laravel::testing::prelude::*;
use serde_json::json;

use super::connect;

#[laravel::test]
async fn webhook_tools_are_read_only_and_omit_secret_values(_app: Application) -> laravel::Result<()> {
    Webhook::factory()
        .state(|webhook, _| {
            webhook
                .name("notify")
                .secret_env("CHARTER_WEBHOOK_BILLING_SECRET")
                .headers(json!([{
                    "name": "Authorization",
                    "valueEnv": "CHARTER_WEBHOOK_NOTIFY_AUTH"
                }]))
        })
        .create()
        .await?;

    let client = connect().await;
    let names = client.tool_names().await;
    assert!(names.iter().any(|name| name == "webhooks_list"));
    assert!(names.iter().any(|name| name == "webhooks_view"));
    assert!(names.iter().any(|name| name == "webhook_deliveries_list"));
    assert!(names.iter().any(|name| name == "webhook_delivery_view"));
    assert!(!names.iter().any(|name| name == "webhooks_create"));

    let listed = client.call("webhooks_list", json!({})).await;
    let listed = listed.assert_ok();
    let text = listed.to_string();
    assert!(text.contains("CHARTER_WEBHOOK_NOTIFY_AUTH"));
    assert!(text.contains("CHARTER_WEBHOOK_BILLING_SECRET"));
    assert!(!text.contains("testing-webhook-secret"));

    let view = client.call("webhooks_view", json!({ "webhook": "notify" })).await;
    view.assert_ok();

    Ok(())
}
