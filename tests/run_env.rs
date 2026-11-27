use mepris::{EnvGuard, cli::RunArgs, commands::run::handle};
use std::{fs, io};
use tempfile::tempdir;

#[test]
fn test_env_not_exists() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH1"]
            script: |
              end=$((SECONDS+10))
              i=1
        
              while [ $SECONDS -lt $end ]; do
                i=$((i+1))
                echo $PATH1
                sleep 1
              done
        "#,
    )
    .expect("Failed to write file.yaml");

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            dry_run: true,
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_err_and(|e| {
        let str = e.to_string();
        str.contains("PATH1") && str.contains("step1")
    }));
}

#[test]
fn test_env_exists() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH2"]
            script: |
              end=$((SECONDS+10))
              i=1
        
              while [ $SECONDS -lt $end ]; do
                i=$((i+1))
                echo $PATH2
                sleep 1
              done
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("PATH2", "something");

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            dry_run: true,
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_ok());
}

#[test]
fn test_env_from_file() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let env_file_path = dir.path().join(".env");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH3_DEP"]
            when: "[[ -v PATH3_DEP ]]"
            provides: [step1-completed]

          - id: "step2"
            env: ["PATH3"]
            script: |
              end=$((SECONDS+10))
              i=1

              while [ $SECONDS -lt $end ]; do
                i=$((i+1))
                echo $PATH3
                sleep 1
              done
            requires:
              - id: step1-completed
                when: "[[ -v PATH3_DEP ]]"
        "#,
    )
    .expect("Failed to write file.yaml");

    fs::write(&env_file_path, "PATH3=what\nPATH3_DEP=what2").expect("Failed to write .env");

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            dry_run: true,
            steps: vec!["step2".to_string()],
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_ok(), "{}", res.unwrap_err());
}

#[test]
fn test_env_from_file_overrides_existing() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let env_file_path = dir.path().join(".env");
    let state_file_path = dir.path().join("state.json");
    let mut output = Vec::new();
    let _guard = EnvGuard::new(
        "MEPRIS_TEST_SCRIPT_OUTPUT",
        state_file_path.to_str().unwrap(),
    );

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH4"]
            script: |
                echo "PATH4=$PATH4"
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard2 = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());
    let _guard3 = EnvGuard::new("PATH4", "old_value");
    fs::write(&env_file_path, "PATH4=new_value").expect("Failed to write .env");

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut output,
    );
    let output = String::from_utf8_lossy(&output);
    assert!(res.is_ok());
    assert!(output.contains("PATH4=new_value"));
}

#[test]
fn test_invalid_env_file() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");
    let env_file_path = dir.path().join(".env");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH5"]
            script: |
                echo "PATH5=$PATH5"
        "#,
    )
    .expect("Failed to write file.yaml");

    fs::write(&env_file_path, "PATH5=\"new value").expect("Failed to write .env");

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            ..Default::default()
        },
        &mut io::sink(),
    );
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("Failed to load .env"));
}

#[test]
fn test_dry_run_show_env_prints_variable_values() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH6"]
            script: |
                echo "PATH6=$PATH6"
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("PATH6", "value6");
    let mut output = Vec::new();

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            dry_run: true,
            show_env: true,
            ..Default::default()
        },
        &mut output,
    );

    assert!(res.is_ok(), "{}", res.as_ref().unwrap_err());
    let output = String::from_utf8_lossy(&output);
    assert!(
        output.contains("env:  PATH6=value6"),
        "unexpected output: {output}"
    );
}

#[test]
fn test_dry_run_without_show_env_hides_variable_values() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = dir.path().join("file.yaml");

    fs::write(
        &file_path,
        r#"
        steps:
          - id: "step1"
            env: ["PATH7"]
            script: |
                echo "PATH7=$PATH7"
        "#,
    )
    .expect("Failed to write file.yaml");

    let _guard = EnvGuard::new("PATH7", "value7");
    let mut output = Vec::new();

    let res = handle(
        RunArgs {
            file: file_path.to_str().unwrap().to_string(),
            dry_run: true,
            ..Default::default()
        },
        &mut output,
    );

    assert!(res.is_ok(), "{}", res.as_ref().unwrap_err());
    let output = String::from_utf8_lossy(&output);
    assert!(
        !output.contains("PATH7=value7"),
        "unexpected output: {output}"
    );
}
