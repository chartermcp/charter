use laravel::testing::prelude::*;
use serde_json::Value;

use super::config::TempConfig;

#[laravel::test]
async fn prune_without_yes_prints_a_structured_refusal(app: Application) -> laravel::Result<()> {
    let config = TempConfig::with("");

    let result = app.command(&config.import("--apply --prune")).await;
    result
        .assert_exit_code(6)
        .assert_error_output_contains("error[args.confirmation_required]:")
        .assert_error_output_contains("Pass --yes to confirm")
        .assert_error_output_contains("next steps:");

    assert!(result.output().is_empty(), "failures must not write stdout");

    Ok(())
}

#[laravel::test]
async fn json_failures_emit_one_stderr_object(app: Application) -> laravel::Result<()> {
    let config = TempConfig::with("");

    let result = app
        .command(&format!("{} --json", config.import("--apply --prune")))
        .await;
    result.assert_exit_code(6);

    assert!(result.output().is_empty(), "failures must not write stdout");

    let value: Value = serde_json::from_str(result.error_output().trim())?;
    let error = &value["error"];
    assert_eq!(error["code"], "args.confirmation_required");
    assert!(error["summary"].as_str().unwrap().contains("Pass --yes"));
    assert!(error["detail"].is_null());
    assert_eq!(error["fields"], serde_json::json!([]));
    assert!(!error["next_steps"].as_array().unwrap().is_empty());
    assert_eq!(error["exit_code"], 6);

    Ok(())
}

#[laravel::test]
async fn an_unknown_ledger_id_exits_not_found(app: Application) -> laravel::Result<()> {
    app.command("ledger:view ffffffff")
        .await
        .assert_exit_code(3)
        .assert_error_output_contains("error[lookup.not_found]:")
        .assert_error_output_contains("no ledger entry starts with `ffffffff`");

    Ok(())
}

#[laravel::test]
async fn export_refuses_to_overwrite_with_conflict(app: Application) -> laravel::Result<()> {
    let export = TempConfig::with("# existing\n");

    app.command(&export.export())
        .await
        .assert_exit_code(4)
        .assert_error_output_contains("error[file.exists]:")
        .assert_error_output_contains("will not be overwritten");

    Ok(())
}
