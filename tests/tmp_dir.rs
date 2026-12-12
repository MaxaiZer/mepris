use mepris::{
    EnvGuard, cli::ResumeArgs, cli::RunArgs, commands::resume, commands::run::handle,
    run_with_tracing,
};
use serial_test::serial;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

struct Capture(Vec<u8>);
impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn write_entry(dir: &Path, yaml: &str) -> PathBuf {
    let file_path = dir.join("file.yaml");
    fs::write(&file_path, yaml).expect("Failed to write file.yaml");
    file_path
}

fn run_entry(file_path: &Path) -> String {
    let state_file_path = file_path.with_extension("state.json");
    let _guard = EnvGuard::new("MEPRIS_TEST_SCRIPT_OUTPUT", "1");
    let _guard2 = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());

    let mut out = Capture(Vec::new());
    let _ = run_with_tracing(false, || {
        handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                ..Default::default()
            },
            &mut out,
        )
        .expect("handle failed");
    });
    String::from_utf8_lossy(&out.0).into_owned()
}

// The script echoes its tmp dir as `tmp=<path>` so tests can assert on it.
const TMP_ECHO: &str = "echo tmp=${MEPRIS_TMP_DIR}";

#[test]
#[serial]
fn test_tmp_dir_shared_between_steps() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = write_entry(
        dir.path(),
        r#"
        steps:
          - id: "producer"
            script: |
              echo hello-artifact > "$MEPRIS_TMP_DIR/artifact.txt"
          - id: "consumer"
            script: |
              cat "$MEPRIS_TMP_DIR/artifact.txt"
        "#,
    );

    let output = run_entry(&file_path);

    assert!(
        output.contains("hello-artifact"),
        "consumer did not see the artifact written by producer:\n{output}"
    );
}

#[test]
#[serial]
fn test_tmp_dir_visible_in_when_and_check_scripts() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = write_entry(
        dir.path(),
        r#"
        steps:
          - id: "producer"
            when: |
              echo from-when > "$MEPRIS_TMP_DIR/when.txt"
            script: |
              cat "$MEPRIS_TMP_DIR/when.txt"
          - id: "checked"
            check: |
              echo from-check > "$MEPRIS_TMP_DIR/check.txt"
          - id: "verifier"
            script: |
              cat "$MEPRIS_TMP_DIR/check.txt"
        "#,
    );

    let output = run_entry(&file_path);

    assert!(
        output.contains("from-when"),
        "script did not see what the when-script wrote to $MEPRIS_TMP_DIR:\n{output}"
    );
    assert!(
        output.contains("from-check"),
        "script did not see what the check-script wrote to $MEPRIS_TMP_DIR:\n{output}"
    );
}

#[test]
#[serial]
fn test_tmp_dir_is_reused_by_resume() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = write_entry(
        dir.path(),
        r#"
        steps:
          - id: "producer"
            script: |
              echo persisted-artifact > "$MEPRIS_TMP_DIR/artifact.txt"
          - id: "consumer"
            script: |
              if [ ! -f "$MEPRIS_TMP_DIR/retry-marker" ]; then
                touch "$MEPRIS_TMP_DIR/retry-marker"
                exit 1
              fi
              cat "$MEPRIS_TMP_DIR/artifact.txt"
        "#,
    );

    let state_file_path = file_path.with_extension("state.json");
    let _guard = EnvGuard::new("MEPRIS_TEST_SCRIPT_OUTPUT", "1");
    let _guard2 = EnvGuard::new("MEPRIS_STATE_PATH", state_file_path.to_str().unwrap());

    let mut first_out = Capture(Vec::new());
    let mut first_res = None;
    let _ = run_with_tracing(false, || {
        first_res = Some(handle(
            RunArgs {
                file: file_path.to_str().unwrap().to_string(),
                ..Default::default()
            },
            &mut first_out,
        ));
    });
    let first_res = first_res.expect("closure did not run");
    assert!(
        first_res.is_err(),
        "first run should fail, but succeeded with output:\n{}",
        String::from_utf8_lossy(&first_out.0)
    );

    let mut second_out = Capture(Vec::new());
    let mut second_res = None;
    let _ = run_with_tracing(false, || {
        second_res = Some(resume::handle(
            ResumeArgs {
                interactive: false,
                dry_run: false,
                show_skipped: false,
                show_env: false,
                debug: false,
            },
            &mut second_out,
        ));
    });
    let second_res = second_res.expect("closure did not run");
    let output = String::from_utf8_lossy(&second_out.0);

    assert!(
        second_res.is_ok(),
        "resume failed: {:?}\n{output}",
        second_res.as_ref().err()
    );
    assert!(
        output.contains("persisted-artifact"),
        "resume did not see the artifact written by the completed step:\n{output}"
    );
}

fn run_binary(args: &[&str], stdin_input: &str, dir: &Path, state_file: &Path) -> (bool, String) {
    use std::process::{Command, Stdio};

    let mut child = Command::new(env!("CARGO_BIN_EXE_mepris"))
        .args(args)
        .current_dir(dir)
        .env("MEPRIS_STATE_PATH", state_file)
        .env("MEPRIS_TEST_SCRIPT_OUTPUT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn mepris");
    child
        .stdin
        .take()
        .expect("failed to take stdin")
        .write_all(stdin_input.as_bytes())
        .expect("failed to write stdin");
    let out = child.wait_with_output().expect("failed to wait for mepris");

    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
#[serial]
fn test_tmp_dir_kept_after_interactive_abort_and_reused_by_resume() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = write_entry(
        dir.path(),
        r#"
        steps:
          - id: "probe"
            script: |
              echo tmp=$MEPRIS_TMP_DIR
        "#,
    );
    let state_file_path = file_path.with_extension("state.json");

    let (ok, output) = run_binary(
        &["run", "-f", "file.yaml", "-i"],
        "a\n",
        dir.path(),
        &state_file_path,
    );
    assert!(
        ok,
        "aborted interactive run should exit successfully:\n{output}"
    );

    let state: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(&state_file_path).expect("state file was not written"),
    )
    .expect("state file is not valid JSON");
    assert_eq!(state["completed"], false);
    let tmp = state["tmp_dir"]
        .as_str()
        .expect("tmp_dir was not recorded in state")
        .to_string();
    assert!(
        Path::new(&tmp).is_dir(),
        "tmp dir was removed after interactive abort"
    );

    let (ok, output) = run_binary(&["resume"], "r\n", dir.path(), &state_file_path);
    assert!(ok, "resume after abort failed:\n{output}");
    assert!(
        output.contains(&format!("tmp={tmp}")),
        "resume did not reuse the aborted run's tmp dir {tmp}:\n{output}"
    );
    assert!(
        !Path::new(&tmp).exists(),
        "tmp dir should be removed after a successful run"
    );
}

#[test]
#[serial]
fn test_tmp_dir_is_set_and_unique_per_run() {
    let dir = tempdir().expect("Failed to create temp dir");
    let file_path = write_entry(
        dir.path(),
        &format!(
            r#"
            steps:
              - id: "echoer"
                script: |
                  {TMP_ECHO}
            "#
        ),
    );

    let first = run_entry(&file_path);
    let second = run_entry(&file_path);

    let path = |out: &str| -> String {
        out.lines()
            .find_map(|line| line.strip_prefix("tmp="))
            .unwrap_or_else(|| panic!("tmp= line not found in output:\n{out}"))
            .to_string()
    };

    let first_path = PathBuf::from(path(&first));
    let second_path = PathBuf::from(path(&second));

    assert!(first_path.is_absolute(), "not absolute: {first_path:?}");
    assert_ne!(first_path, second_path, "tmp dir must be unique per run");
    // removed after the run finishes
    assert!(!first_path.exists(), "first run tmp dir still exists");
    assert!(!second_path.exists(), "second run tmp dir still exists");
}
