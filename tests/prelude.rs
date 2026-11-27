use mepris::{EnvGuard, cli::RunArgs, commands::run::handle as run_handle};
use std::{fs, io};
use tempfile::tempdir;

#[test]
fn test_prelude_defaults_and_step_append() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let state_file_path = dir.path().join("state.json");
    let mut output = Vec::new();

    fs::write(dir.path().join("common.sh"), "helper_greet() { echo \"hello from common\"; }\n")
        .expect("Failed to write common.sh");
    fs::write(dir.path().join("extra.sh"), "helper_extra() { echo \"hello from extra\"; }\n")
        .expect("Failed to write extra.sh");

    fs::write(
        &file_path,
        r#"
        defaults:
          windows_shell: bash
          prelude: ./common.sh
        steps:
          - id: "step1"
            prelude: ./extra.sh
            script: |
              helper_greet
              helper_extra
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("MEPRIS_TEST_SCRIPT_OUTPUT", "1");
    let _guard2 = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());

    let res = run_handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut output,
    );
    let output = String::from_utf8_lossy(&output);
    assert!(res.is_ok(), "{}", res.as_ref().unwrap_err());
    assert!(output.contains("hello from common"), "{output}");
    assert!(output.contains("hello from extra"), "{output}");
}

#[test]
fn test_prelude_with_env_var_path() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let state_file_path = dir.path().join("state.json");
    let mut output = Vec::new();

    let lib_dir = dir.path().join("lib");
    fs::create_dir(&lib_dir).expect("Failed to create lib dir");
    fs::write(lib_dir.join("common.sh"), "helper_greet() { echo \"hello from lib\"; }\n")
        .expect("Failed to write common.sh");

    fs::write(
        &file_path,
        r#"
        defaults:
          windows_shell: bash
          prelude: '${MEPRIS_PRELUDE_TEST_LIB}/common.sh'
        steps:
          - id: "step1"
            script: |
              helper_greet
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("MEPRIS_TEST_SCRIPT_OUTPUT", "1");
    let _guard2 = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());
    let _guard3 = EnvGuard::new("MEPRIS_PRELUDE_TEST_LIB", lib_dir.to_str().unwrap());

    let res = run_handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut output,
    );
    let output = String::from_utf8_lossy(&output);
    assert!(res.is_ok(), "{}", res.as_ref().unwrap_err());
    assert!(output.contains("hello from lib"), "{output}");
}

#[test]
fn test_prelude_missing_file_error() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let state_file_path = dir.path().join("state.json");

    fs::write(
        &file_path,
        r#"
        defaults:
          windows_shell: bash
          prelude: ./not_there.sh
        steps:
          - id: "step1"
            script: |
              echo hi
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());

    let res = run_handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_err_and(|e| e.to_string().contains("prelude file")));
}

#[test]
fn test_prelude_undefined_env_var_error() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let state_file_path = dir.path().join("state.json");

    fs::write(
        &file_path,
        r#"
        defaults:
          windows_shell: bash
          prelude: '${MEPRIS_PRELUDE_UNSET_12345}/common.sh'
        steps:
          - id: "step1"
            script: |
              echo hi
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());

    let res = run_handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_err_and(|e| {
        let msg = e.to_string();
        msg.contains("undefined environment variable") && msg.contains("MEPRIS_PRELUDE_UNSET_12345")
    }));
}
