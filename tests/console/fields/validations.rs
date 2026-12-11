use app::support::field_validations;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn string_fields_allow_the_core_text_rules(_app: Application) -> laravel::Result<()> {
    let names: Vec<_> = field_validations::allowed_rules("string")
        .iter()
        .map(|spec| spec.name)
        .collect();

    assert!(names.contains(&"min_length"));
    assert!(names.contains(&"max_length"));
    assert!(names.contains(&"email"));
    assert!(names.contains(&"regex"));
    assert!(!names.contains(&"min_value"));

    Ok(())
}

#[laravel::test]
async fn number_fields_allow_numeric_rules(_app: Application) -> laravel::Result<()> {
    let names: Vec<_> = field_validations::allowed_rules("number")
        .iter()
        .map(|spec| spec.name)
        .collect();

    assert!(names.contains(&"min_value"));
    assert!(names.contains(&"between"));
    assert!(!names.contains(&"email"));

    Ok(())
}

#[laravel::test]
async fn parse_validations_rejects_disallowed_rules(_app: Application) -> laravel::Result<()> {
    let error = field_validations::parse_validations("string", &json!({ "min_value": 1 }))
        .expect_err("min_value is not allowed on string");

    assert!(error.contains("not allowed"));

    Ok(())
}

#[laravel::test]
async fn parse_validations_rejects_required_in_object(_app: Application) -> laravel::Result<()> {
    let error = field_validations::parse_validations("string", &json!({ "required": true }))
        .expect_err("required belongs on the binding flag");

    assert!(error.contains("binding flag"));

    Ok(())
}

#[laravel::test]
async fn coerce_default_value_requires_numbers_for_number_fields(_app: Application) -> laravel::Result<()> {
    assert_eq!(
        field_validations::coerce_default_value("number", "42").unwrap(),
        json!(42)
    );
    assert!(
        field_validations::coerce_default_value("number", "nope")
            .unwrap_err()
            .contains("number")
    );

    Ok(())
}

#[laravel::test]
async fn parse_validations_rejects_invalid_regex_patterns(_app: Application) -> laravel::Result<()> {
    let error = field_validations::parse_validations("string", &json!({ "regex": "[unterminated" }))
        .expect_err("invalid regex should fail");

    assert!(error.to_lowercase().contains("regex") || error.to_lowercase().contains("invalid"));

    field_validations::parse_validations("string", &json!({ "regex": r"\A[a-z]+\z" }))
        .expect("valid regex should parse");

    assert!(
        field_validations::validate_regex_pattern("")
            .unwrap_err()
            .contains("empty")
    );

    Ok(())
}

#[laravel::test]
async fn parse_validations_rejects_inverted_between_ranges(_app: Application) -> laravel::Result<()> {
    let error = field_validations::parse_validations("number", &json!({ "between": [10, 1] }))
        .expect_err("min > max should fail");

    assert!(error.contains("cannot be greater"));

    Ok(())
}

#[laravel::test]
async fn parse_validations_rejects_zero_multiple_of(_app: Application) -> laravel::Result<()> {
    let error = field_validations::parse_validations("number", &json!({ "multiple_of": 0 }))
        .expect_err("zero divisor should fail");

    assert!(error.contains("zero"));

    Ok(())
}

#[laravel::test]
async fn email_rule_rejects_invalid_default_values(app: Application) -> laravel::Result<()> {
    let _app = app;
    let mut validations = serde_json::Map::new();
    validations.insert("email".to_string(), json!(true));

    let error = field_validations::validate_value("email", &json!("not-an-email"), &validations)
        .await
        .expect_err("invalid email should fail");

    assert!(!error.is_empty());

    field_validations::validate_value("email", &json!("editor@example.com"), &validations)
        .await
        .expect("valid email should pass");

    Ok(())
}
