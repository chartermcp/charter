use std::io::Cursor;

use prompt::{Ask, Confirm, Error, Select};

fn input(s: &str) -> Cursor<Vec<u8>> {
    Cursor::new(s.as_bytes().to_vec())
}

#[test]
fn takes_the_typed_answer() {
    let mut out = Vec::new();
    let got = Ask::text("Name")
        .interact_on(&mut input("charter\n"), &mut out)
        .unwrap();
    assert_eq!(got, "charter");
    assert_eq!(String::from_utf8(out).unwrap(), "Name: ");
}

#[test]
fn empty_line_takes_the_default_and_shows_it() {
    let mut out = Vec::new();
    let got = Ask::text("Name")
        .default("charter")
        .interact_on(&mut input("\n"), &mut out)
        .unwrap();
    assert_eq!(got, "charter");
    assert_eq!(String::from_utf8(out).unwrap(), "Name [charter]: ");
}

#[test]
fn parses_into_the_requested_type() {
    let mut out = Vec::new();
    let port: u16 = Ask::new("Port")
        .interact_on(&mut input("8080\n"), &mut out)
        .unwrap();
    assert_eq!(port, 8080);
}

#[test]
fn reprompts_on_a_parse_error_then_succeeds() {
    let mut out = Vec::new();
    let port: u16 = Ask::new("Port")
        .interact_on(&mut input("http\n8080\n"), &mut out)
        .unwrap();
    assert_eq!(port, 8080);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("invalid digit"), "got: {printed}");
}

#[test]
fn runs_validators_against_the_parsed_value() {
    let mut out = Vec::new();
    let port: u16 = Ask::new("Port")
        .validate(|p: &u16| {
            if *p >= 1024 {
                Ok(())
            } else {
                Err("must be 1024 or above".into())
            }
        })
        .interact_on(&mut input("80\n9000\n"), &mut out)
        .unwrap();
    assert_eq!(port, 9000);
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("must be 1024 or above")
    );
}

#[test]
fn gives_up_after_max_attempts() {
    let mut out = Vec::new();
    let err = Ask::<u16>::new("Port")
        .max_attempts(2)
        .interact_on(&mut input("a\nb\nc\n"), &mut out)
        .unwrap_err();
    assert!(matches!(err, Error::Rejected(_)));
}

#[test]
fn eof_falls_back_to_the_default() {
    let mut out = Vec::new();
    let got = Ask::text("Name")
        .default("charter")
        .interact_on(&mut input(""), &mut out)
        .unwrap();
    assert_eq!(got, "charter");
}

#[test]
fn eof_without_a_default_is_an_error() {
    let mut out = Vec::new();
    let err = Ask::text("Name")
        .interact_on(&mut input(""), &mut out)
        .unwrap_err();
    assert!(matches!(err, Error::Eof));
}

#[test]
fn confirm_accepts_words_and_letters() {
    for (typed, expected) in [
        ("y\n", true),
        ("YES\n", true),
        ("n\n", false),
        ("No\n", false),
    ] {
        let mut out = Vec::new();
        let got = Confirm::new("Sure")
            .interact_on(&mut input(typed), &mut out)
            .unwrap();
        assert_eq!(got, expected, "input {typed:?}");
    }
}

#[test]
fn confirm_reprompts_instead_of_reading_junk_as_no() {
    let mut out = Vec::new();
    let got = Confirm::new("Sure")
        .default(false)
        .interact_on(&mut input("maybe\ny\n"), &mut out)
        .unwrap();
    assert!(got);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("[y/N]"));
    assert!(printed.contains("please answer y or n"));
}

#[test]
fn select_returns_the_item_and_index() {
    let mut out = Vec::new();
    let (index, item) = Select::new("Mode", ["fast", "thorough"])
        .interact_indexed_on(&mut input("2\n"), &mut out)
        .unwrap();
    assert_eq!((index, item), (1, "thorough"));
    let printed = String::from_utf8(out).unwrap();
    assert!(
        printed.contains("  1 - fast\n  2 - thorough\n"),
        "got: {printed}"
    );
}

#[test]
fn select_rejects_out_of_range_without_panicking() {
    // "0" is the input that indexes to -1 and panics in the Go original.
    let mut out = Vec::new();
    let got = Select::new("Mode", ["fast", "thorough"])
        .interact_on(&mut input("0\n5\n1\n"), &mut out)
        .unwrap();
    assert_eq!(got, "fast");
}

#[test]
fn select_default_is_one_based_in_the_prompt() {
    let mut out = Vec::new();
    let got = Select::new("Mode", ["fast", "thorough"])
        .default(1)
        .interact_on(&mut input("\n"), &mut out)
        .unwrap();
    assert_eq!(got, "thorough");
    assert!(String::from_utf8(out).unwrap().contains("Mode [2]: "));
}

#[test]
fn select_rejects_a_bad_default_at_runtime() {
    let mut out = Vec::new();
    let err = Select::new("Mode", ["fast"])
        .default(9)
        .interact_on(&mut input("1\n"), &mut out)
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)));
}

#[test]
fn empty_select_is_a_config_error() {
    let mut out = Vec::new();
    let err = Select::<String>::new("Mode", [])
        .interact_on(&mut input("1\n"), &mut out)
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)));
}

#[test]
fn works_with_non_display_types_like_pathbuf() {
    use std::path::PathBuf;
    let mut out = Vec::new();
    let root: PathBuf = Ask::new("Root")
        .default_labeled(PathBuf::from("."), ".")
        .interact_on(&mut input("\n"), &mut out)
        .unwrap();
    assert_eq!(root, PathBuf::from("."));
    assert_eq!(String::from_utf8(out).unwrap(), "Root [.]: ");
}
