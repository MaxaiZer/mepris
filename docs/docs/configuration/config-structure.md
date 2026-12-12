---
sidebar_position: 1
---

# Config structure

### Includes (optional)

You can split your configuration into multiple YAML files using the `includes` field. For example:

```yaml
includes:
  - terminal.yaml
  - vpn.yaml
```

### Defaults (optional)

You can override the default settings:

```yaml
defaults:
  windows_package_manager: winget # or scoop / choco
  windows_shell: powershell # or pwsh
  linux_shell: bash # or pwsh
  macos_shell: bash # or pwsh
  prelude: ./scripts/helpers.ps1 # optional, see Prelude below
```
These defaults apply to all included config files, unless overridden.

### Steps

Every step must contain a unique `id` field.

Each step supports the following **optional** fields:
- `os`: Filters step execution by operating system (see [Filtering by os](filtering.md#by-os)).
- `env`: A list of required environment variables. Program validates that all required environment variables are set before starting the run.
- `pre_script`: A script that runs before installing packages or the main script. Purpose: prepare the environment for installing packages (for example, adding repositories or package sources).
- `when`: An arbitrary script-filter (see [Filtering by script](filtering.md#by-script))
- `tags`: List of tags to categorize steps.
- `package_source`: Overrides the default package manager for this step. Possible package managers: `apt`, `dnf`, `pacman`, `flatpak`, `zypper`, `brew`, `scoop`, `choco`, `winget`, `cargo`, `npm`, `uv`. If `aur` is specified, program will use `yay` or `paru` (whichever is available)
- `packages`: List of packages to install via the system or overridden package manager. Can use [Package aliases](package-aliases.md)
- `script`: The main shell script to execute.
- `check`: A verification script used to determine whether the step is completed. (see [Step completion](dependencies.md#step-completion))
- `extends`: Inherit the script fields from another step by id (see [Step templates](step-templates.md)).
- `with`: Environment variable values passed to the referenced step via `extends` (see [Step templates](step-templates.md)).
- `prelude`: One or more files dot-sourced into the step's scripts before they run (see [Prelude](#prelude)).

:::info
Version constraints in `packages` (for example `typescript@5` for npm or `bash>=5.2` for pacman) are passed to the package manager when installing, but installed packages are matched by name only. If a package with the same name is already installed at a different version, it is treated as installed.
:::

### Scripts

Default shell for running scripts is `bash` for Linux/macOS and `powershell` for Windows.

```yaml
script: |
  echo "hello" # shell will depend on current OS
```

To use different shell, specify it explicitly with the syntax:

```yaml
script:
  shell: pwsh
  run: |
    echo "hello" # will use pwsh
```
:::info
Supported shells: `bash`, `powershell` (Windows PowerShell, Windows-only), `pwsh` (PowerShell 7+, cross-platform).  
:::
All scripts (`when`, `pre_script`, `script`, `check`) are executed with their working directory set to the folder where their YAML file resides.

### Prelude

A `prelude` is a file that gets dot-sourced (sourced) before a script runs, so you can keep shared helper functions in one place instead of dot-sourcing them inside every script:

```yaml
defaults:
  prelude: ./scripts/helpers.ps1

steps:
  - id: start-app
    prelude:
      - ./scripts/base.ps1
    script: |
      Use-StartApp # defined in helpers.ps1 or base.ps1
```

- `prelude` accepts a single path or a list of paths.
- Relative paths are resolved against the folder of the YAML file where the `prelude` is declared.
- Paths support the `${VAR}` interpolation from the environment. A path containing `${...}` is used as-is (not joined with the declaring folder).
- `prelude` is available both in `defaults:` (inherited by all steps, appended in the order the config files are included) and on a step (appended after the inherited entries). Duplicate paths are ignored.
- Files are filtered by extension: `.ps1`/`.psm1` are sourced only into `powershell`/`pwsh` scripts, `.sh`/`.bash` only into `bash` scripts, files without a recognized extension are sourced into all of them.
- The prelude is applied to every script kind: `pre_script`, `script`, `check`, `when`, and `when` inside `requires`.
- If a prelude file does not exist, the run fails. `mepris validate` only warns about missing or unresolvable prelude files.

#### Default error policy

Bash scripts are executed with `-e` (fail-fast behavior equivalent to `set -e`). PowerShell / pwsh scripts automatically prepend `$ErrorActionPreference = 'Stop'` and `$PSNativeCommandUseErrorActionPreference = $true`. This means scripts fail immediately if a command returns a non-zero exit code.

### Execution order

After step is filtered by tags / OS / when-script, it executes like this:

- Run the pre-script
- Install packages via the appropriate package manager
- Run the main script
- Run the check-script

### Temporary directory

Every run gets a unique temporary directory exposed to all scripts as `$MEPRIS_TMP_DIR` (PowerShell: `$env:MEPRIS_TMP_DIR`):

- Created by mepris before any script runs, with `0700` permissions on Unix.
- Available in every script kind: `pre_script`, `script`, `check` (both the completion check and the post-run check), `when`, and `when` inside `requires`.
- Preserved when a run fails: `mepris resume` continues with the same directory, so artifacts written by steps that were already completed (and are therefore skipped by `resume`) remain available.
- Removed after a successful run. A new `mepris run` (not a resume) starts with a fresh, empty directory and discards the directory of the previous failed run.
- May be lost across a reboot or when the system cleans up its temp directories; `resume` then starts with a new, empty directory.

Use it for data that should live for the duration of one run (including its resumes):

```yaml
steps:
  - id: fetch-tool
    script: |
      curl -fL https://example.com/tool.tar.gz -o "$MEPRIS_TMP_DIR/tool.tar.gz"

  - id: install-tool
    script: |
      tar -xzf "$MEPRIS_TMP_DIR/tool.tar.gz" -C /usr/local
```

Do not use it for persistent data or secrets — the directory lives only until the run completes successfully (or a new run starts) and may be wiped by a reboot.

If a step needs its own workspace, create a subdirectory yourself (the base directory is shared between steps):

```bash
step_dir="$MEPRIS_TMP_DIR/steps/my-step"
mkdir -p "$step_dir"
```

#### Sharing environment variables between steps

Since each script runs in its own process, variables exported in one script are not visible in the next. Combine the temporary directory with a `prelude` to share them: keep a `env.sh` in `$MEPRIS_TMP_DIR` that scripts append to and dot-source back. Example in bash:

```bash
# helpers.sh
mepris_run_env_load() {
  local file="$MEPRIS_TMP_DIR/env.sh"
  if [ -f "$file" ]; then
    . "$file"
  fi
}

mepris_run_env_set() {
  local name="$1"
  local value="$2"
  printf 'export %s=%q\n' "$name" "$value" >> "$MEPRIS_TMP_DIR/env.sh"
}
```

```yaml
defaults:
  prelude: ./helpers.sh

steps:
  - id: generate-token
    script: |
      mepris_run_env_set TOKEN "$(generate-token)"

  - id: deploy
    script: |
      mepris_run_env_load
      deploy --token "$TOKEN"
```

Notes:

- `mepris_run_env_load` is not called automatically — either call it at the top of the scripts that need the values, or add it to the end of the prelude itself.
- Values written by a step are visible to later steps of the same run, including after `mepris resume`; the file is deleted with the directory once the run completes successfully.

## .env support

If a .env file exists in the working directory **alongside the main YAML config file**, its variables are automatically loaded (override existing ones).
