use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_plamo-tr"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn binary_lists_languages_in_all_output_formats() {
    let json = run(&["language", "list-languages"], b"");
    assert!(json.status.success());
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["Languages"][0]["LanguageCode"], "ja");

    let text = run(&["language", "list-languages", "--output", "text"], b"");
    assert!(text.status.success());
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .starts_with("ja\tJapanese\n")
    );

    let table = run(&["--output", "table", "language", "list-languages"], b"");
    assert!(table.status.success());
    let table = String::from_utf8(table.stdout).unwrap();
    assert!(table.contains("Languages"));
    assert!(table.contains("| ja"));
}

#[test]
fn binary_reports_input_errors_before_authentication() {
    for (args, input) in [
        (&["text", "translate-text"][..], &b""[..]),
        (
            &["text", "translate-text", "--text", "also text", "--stdin"],
            &b""[..],
        ),
        (&["text", "translate-text", "--stdin"], &b" \t\n"[..]),
        (&["text", "translate-text", "--stdin"], &[0xff][..]),
        (&["text", "translate-text", "--text", "file://"], &b""[..]),
    ] {
        let output = run(args, input);
        assert_eq!(output.status.code(), Some(252));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn binary_accepts_stdin_and_html_before_validating_the_language_pair() {
    let output = run(
        &[
            "text",
            "translate-text",
            "--stdin",
            "--input-format",
            "html",
            "--debug",
            "--source-language-code",
            "ko",
            "--target-language-code",
            "fr",
            "--auth-file",
            "synthetic-private-auth-path",
        ],
        "<p>synthetic private text</p>\n".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(254));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("not supported"));
    assert!(!stderr.contains("synthetic private text"));
    assert!(!stderr.contains("synthetic-private-auth-path"));
}
