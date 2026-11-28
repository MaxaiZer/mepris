use mepris::{cli::RunArgs, commands::run::handle, run_with_tracing};
use std::{fs, io};
use tempfile::tempdir;

#[test]
fn test_when_script_output_shown_in_debug() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            when:
              shell: bash
              run: |
                echo when-debug-marker
                exit 1
          - id: "step2"
        "#,
    )
    .expect("Failed to write file.yaml");

    let trace_output = run_with_tracing(true, || {
        handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                debug: true,
                ..Default::default()
            },
            &mut io::sink(),
        )
        .expect("handle failed");
    });

    let trace = trace_output.as_string();

    assert!(
        trace.contains("when-debug-marker"),
        "when-script stdout not shown in debug trace:\n{trace}"
    );
    assert!(
        trace.contains("|  when-debug-marker"),
        "first when-script stdout line is not indented:\n{trace}"
    );
    assert!(
        trace.contains("when-script of step 'step1' exited with code 1"),
        "trace:\n{trace}"
    );
}

#[test]
fn test_when_script_output_hidden_without_debug() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            when:
              shell: bash
              run: |
                echo when-debug-marker
                exit 1
          - id: "step2"
        "#,
    )
    .expect("Failed to write file.yaml");

    let trace_output = run_with_tracing(false, || {
        handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                ..Default::default()
            },
            &mut io::sink(),
        )
        .expect("handle failed");
    });

    let trace = trace_output.as_string();

    assert!(!trace.contains("when-debug-marker"), "trace:\n{trace}");
}

#[test]
fn test_check_script_output_shown_in_debug() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            check:
              shell: bash
              run: |
                echo check-debug-marker
        "#,
    )
    .expect("Failed to write file.yaml");

    let trace_output = run_with_tracing(true, || {
        handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                debug: true,
                ..Default::default()
            },
            &mut io::sink(),
        )
        .expect("handle failed");
    });

    let trace = trace_output.as_string();

    assert!(
        trace.contains("check-debug-marker"),
        "check-script stdout not shown in debug trace:\n{trace}"
    );
    assert!(
        trace.contains("check-script of step 'step1' succeeded"),
        "trace:\n{trace}"
    );
}

#[test]
fn test_require_when_script_output_shown_in_debug() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "dep"
            provides: [thing]
          - id: "step1"
            requires:
              - id: thing
                when:
                  shell: bash
                  run: |
                    echo require-when-marker
                    exit 1
        "#,
    )
    .expect("Failed to write file.yaml");

    let trace_output = run_with_tracing(true, || {
        handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                debug: true,
                ..Default::default()
            },
            &mut io::sink(),
        )
        .expect("handle failed");
    });

    let trace = trace_output.as_string();

    assert!(
        trace.contains("require-when-marker"),
        "require when-script stdout not shown in debug trace:\n{trace}"
    );
    assert!(
        trace.contains("require 'thing' when-script of step 'step1' exited with code 1"),
        "trace:\n{trace}"
    );
}
