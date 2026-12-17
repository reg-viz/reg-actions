//! End-to-end tests for the sandboxed image comparison engine.

use std::fs;
use std::path::PathBuf;

use reg_actions::compare::{run_compare, CompareInput, CompareOutput};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn make_tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir()
        .join("reg_actions_e2e")
        .join(format!("{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn same_image_against_itself_is_passed() {
    let actual = make_tmp("actual_same");
    let expected = make_tmp("expected_same");
    let diff = make_tmp("diff_same");
    let report = make_tmp("report_same");

    let src = fixture_dir().join("images/sample.png");
    fs::copy(&src, actual.join("sample.png")).unwrap();
    fs::copy(&src, expected.join("sample.png")).unwrap();

    let input = CompareInput {
        actual_dir: actual,
        expected_dir: expected,
        diff_dir: diff,
        json: report.join("reg.json"),
        report: report.join("report.html"),
        url_prefix: String::new(),
        threshold_pixel: None,
        threshold_rate: 0.0,
        matching_threshold: 0.0,
        enable_antialias: false,
    };

    let result = run_compare(&input).expect("run_compare succeeds");
    eprintln!("result = {result:#?}");
    assert!(
        result.passed_items.iter().any(|s| s.contains("sample.png")),
        "expected 'sample.png' in passed_items, got: {:?}",
        result.passed_items
    );
    assert!(result.failed_items.is_empty());
    assert!(result.new_items.is_empty());
}

#[test]
fn new_image_with_no_expected_is_new() {
    let actual = make_tmp("actual_new");
    let expected = make_tmp("expected_new");
    let diff = make_tmp("diff_new");
    let report = make_tmp("report_new");

    let src = fixture_dir().join("images/sample.png");
    fs::copy(&src, actual.join("only-actual.png")).unwrap();

    let input = CompareInput {
        actual_dir: actual,
        expected_dir: expected,
        diff_dir: diff,
        json: report.join("reg.json"),
        report: report.join("report.html"),
        url_prefix: String::new(),
        threshold_pixel: None,
        threshold_rate: 0.0,
        matching_threshold: 0.0,
        enable_antialias: false,
    };

    let result = run_compare(&input).expect("run_compare succeeds");
    eprintln!("result = {result:#?}");
    assert!(
        result
            .new_items
            .iter()
            .any(|s| s.contains("only-actual.png")),
        "expected 'only-actual.png' in new_items, got: {:?}",
        result.new_items
    );
}

fn compare_fixture(
    name: &str,
    actual_png: &[u8],
    expected_png: &[u8],
) -> (CompareOutput, PathBuf, PathBuf) {
    let actual = make_tmp(&format!("actual_{name}"));
    let expected = make_tmp(&format!("expected_{name}"));
    let diff = make_tmp(&format!("diff_{name}"));
    let report = make_tmp(&format!("report_{name}"));

    fs::write(actual.join("tall.png"), actual_png).unwrap();
    fs::write(expected.join("tall.png"), expected_png).unwrap();

    let result = run_compare(&CompareInput {
        actual_dir: actual,
        expected_dir: expected,
        diff_dir: diff.clone(),
        json: report.join("reg.json"),
        report: report.join("report.html"),
        url_prefix: String::new(),
        threshold_pixel: None,
        threshold_rate: 0.06,
        matching_threshold: 0.5,
        enable_antialias: true,
    })
    .expect("tall screenshots can be compared");
    (result, diff, report)
}

#[test]
fn tall_document_screenshots_are_compared() {
    let (result, _, report) = compare_fixture(
        "tall",
        include_bytes!("fixtures/tall-actual.png"),
        include_bytes!("fixtures/tall-expected.png"),
    );

    assert_eq!(result.passed_items, ["tall.png"]);
    assert!(result.failed_items.is_empty());
    assert!(result.diff_items.is_empty());
    assert!(report.join("reg.json").is_file());
    assert!(report.join("report.html").is_file());
}

#[test]
fn changes_taller_than_webp_are_saved_as_png() {
    let (result, diff, _) = compare_fixture(
        "oversized",
        include_bytes!("fixtures/oversized-actual.png"),
        include_bytes!("fixtures/oversized-expected.png"),
    );

    assert_eq!(result.failed_items, ["tall.png"]);
    assert_eq!(result.diff_items, ["tall.png"]);
    assert!(diff.join("tall.png").is_file());
}

#[test]
fn normal_changes_are_saved_as_webp() {
    let (result, diff, _) = compare_fixture(
        "webp",
        include_bytes!("../images/sample.png"),
        include_bytes!("../logo.png"),
    );
    assert_eq!(result.diff_items, ["tall.webp"]);
    let bytes = fs::read(diff.join("tall.webp")).unwrap();
    assert_eq!(&bytes[8..12], b"WEBP");
}

#[test]
fn malformed_input_fails_without_a_diff() {
    let (result, _, _) = compare_fixture(
        "invalid",
        b"invalid",
        include_bytes!("../images/sample.png"),
    );
    assert_eq!(result.failed_items, ["tall.png"]);
    assert!(result.diff_items.is_empty());
}

#[test]
fn guest_walks_nested_inputs_and_streams_multiple_diffs() {
    let root = tempfile::tempdir().unwrap();
    let input = CompareInput {
        actual_dir: root.path().join("1_actual"),
        expected_dir: root.path().join("2_expected"),
        diff_dir: root.path().join("0_diff"),
        json: root.path().join("reg.json"),
        report: root.path().join("report.html"),
        url_prefix: String::new(),
        threshold_pixel: None,
        threshold_rate: 0.0,
        matching_threshold: 0.0,
        enable_antialias: false,
    };
    for (dir, file) in [
        (&input.actual_dir, "images/sample.png"),
        (&input.expected_dir, "logo.png"),
    ] {
        fs::create_dir_all(dir.join("nested")).unwrap();
        for name in ["a.png", "nested/b.png"] {
            fs::copy(fixture_dir().join(file), dir.join(name)).unwrap();
        }
    }
    fs::copy(
        fixture_dir().join("logo.png"),
        input.expected_dir.join("deleted.png"),
    )
    .unwrap();
    let result = run_compare(&input).unwrap();
    assert_eq!(result.deleted_items, ["deleted.png"]);
    assert_eq!(result.failed_items, ["a.png", "nested/b.png"]);
    assert_eq!(result.diff_items, ["a.webp", "nested/b.webp"]);
    for name in result.diff_items {
        assert!(input.diff_dir.join(name).is_file());
    }
    assert!(fs::read_to_string(input.report)
        .unwrap()
        .contains("nested/b.webp"));
}
