---
sidebar_position: 2
---

# Usage

Use `mepris --help` to see all available commands and options.

## Core commands

### Run

```bash
mepris run -f config.yaml
```

Executes steps from the configuration file.

#### Useful options

```bash
mepris run -f config.yaml -t "backend && !docker"
mepris run -f config.yaml -s step1 -s step2
mepris run -f config.yaml -i
mepris run -f config.yaml --dry-run --show-skipped
mepris run -f config.yaml --dry-run --show-env
```

* `-t, --tag` — filter steps using a tag expression
* `-s, --step` — run only specific steps by ID
* `-i, --interactive` — confirm each step before execution
* `-d, --dry-run` — show execution plan without running anything
* `--show-skipped` — show steps that would be skipped (requires `--dry-run`)
* `--show-env` — show each step's `env` variables and resolved `with` values (requires `--dry-run`)
* `--debug` — enable debug output (shows script execution time, exit codes, stdout/stderr of `when`/`check` scripts, etc.)

Dry-run output example:
```
Legend: 🟢 - selected; unmarked - pulled dependency

From config.yaml:
  🚀 Would run step install_postgres (dependency of setup_db)
  📦 Would install packages postgres (pacman)
  🚀 Would run step setup_db (pending steps: install_postgres) 🟢
  ✅ Step install-rust completed 🟢
```

With `--show-env` every step gets its environment listed: declared `env` variables with their current values (taken from the environment mepris itself runs in, including `.env`) and the values `mepris` resolved from `with`.
```
From start.yaml:
  🚀 Would run step start-server (pending steps: start-rabbitmq)
     env:  SERVER_CONNECTION_STRING=Server=127.0.0.1;Port=5432;Username=postgres;Password=postgres;Database=MyDB
     with: EXE_PATH=C:\repos\server\src\bin\Debug\net6.0\Server.exe
           WINDOW_TITLE=My-Server
```
---

### Resume

```bash
mepris resume
```

Resumes the last failed run.

```bash
mepris resume -i
mepris resume --dry-run --show-skipped
```

* `-i` — resume in interactive mode (for example, to skip failed step)
* `-d, --dry-run` — show execution plan without running anything
* `--show-skipped` — show steps that would be skipped (requires `--dry-run`)
* `--show-env` — show each step's `env` variables and resolved `with` values (requires `--dry-run`)
* `--debug` — enable debug output (shows script execution time, exit codes, stdout/stderr of `when`/`check` scripts, etc.)

---

## Discovery & tooling

### List steps

```bash
mepris list-steps -f config.yaml
```

Shows available steps.

```bash
mepris list-steps -f config.yaml -t "backend && !docker"
mepris list-steps -f config.yaml --plain
mepris list-steps -f config.yaml --all
```

* `--plain` — output only step IDs
* `--all` — include steps that don’t match current OS

Primarily intended for use in shell completions.

---

### List tags

Shows all tags.

```bash
mepris list-tags -f config.yaml
```

Primarily intended for use in shell completions.

---

### Validate

```bash
mepris validate -f config.yaml
```

Validate configuration and script syntax.  
If no steps are selected via filters, scripts of all steps are validated. Otherwise, only scripts of selected steps are validated.

```bash
mepris validate -f config.yaml -t "backend && !docker"
mepris validate -f config.yaml -s step1 -s step2
```

Filtering works the same as in the run command.

---

## Shell completion

| Shell        | Installation command (in config)                                                                                                                                             |
|--------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Bash         | `source <(mepris completion bash)`                                                                                                                                           |
| Zsh          | `autoload -Uz compinit` <br/> `compinit` <br/> `source <(mepris completion zsh)`                                                                                             |
| Fish         | `mepris completion fish \| source`                                                                                                                                           |
| Powershell   | `Invoke-Expression (& mepris completion powershell \| Out-String)`                                                                                                           |
| Nushell      | `mkdir ($nu.data-dir \| path join "vendor/autoload")` <br/> `mepris completion nushell \| save -f (` <br/> `$nu.data-dir \| path join "vendor/autoload/mepris.nu"` <br/> `)` |

Provides context-aware completion for steps and tags.
