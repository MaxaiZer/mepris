use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "mepris")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Declarative environment bootstrapper", long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    #[command(about = "Execute steps from configuration file", long_about = None)]
    Run(RunArgs),
    #[command(about = "Resume failed run", long_about = None)]
    Resume(ResumeArgs),
    #[command(
        about = "Validate configuration and script syntax",
        long_about = "Validate configuration and script syntax.\n\
        If no steps are selected via filters, scripts of all steps are validated. Otherwise, only scripts of selected steps are checked."
    )]
    Validate(ValidateArgs),
    #[command(about = "List steps", long_about = None)]
    ListSteps(ListStepsArgs),
    #[command(about = "List tags", long_about = None)]
    ListTags(ListTagsArgs),
    #[command(about = "Generate shell completion scripts")]
    Completion(CompletionArgs),
}

#[derive(Args, Default)]
pub struct ValidateArgs {
    #[arg(short, long, required = true, help = "Path to configuration YAML file")]
    pub file: String,
    #[arg(
        short,
        long = "tag",
        help = "Filter steps by tags expression, e.g. !(tag1 || tag2) && tag3"
    )]
    pub tags_expr: Option<String>,
    #[arg(short, long = "step", help = "Filter steps by their IDs")]
    pub steps: Vec<String>,
}

#[derive(Args, Default)]
pub struct RunArgs {
    #[arg(short, long, required = true, help = "Path to configuration YAML file")]
    pub file: String,
    #[arg(
        short,
        long = "tag",
        help = "Filter steps by tags expression, e.g. !(tag1 || tag2) && tag3"
    )]
    pub tags_expr: Option<String>,
    #[arg(short, long = "step", help = "Run only specific steps by their IDs")]
    pub steps: Vec<String>,
    #[arg(
        short,
        long,
        help = "Enable interactive mode (ask confirmation before each step)"
    )]
    pub interactive: bool,
    #[arg(
        short,
        long,
        help = "Enable dry-run mode (no scripts or packages executed)"
    )]
    pub dry_run: bool,
    #[arg(
        long,
        help = "Show steps that would be skipped in dry-run mode",
        requires = "dry_run"
    )]
    pub show_skipped: bool,
    #[arg(
        long,
        help = "Show steps' environment variables (declared 'env' and resolved 'with' values)",
        requires = "dry_run"
    )]
    pub show_env: bool,
    #[arg(
        long,
        help = "Enable debug output (shows script execution time, exit codes, etc.)"
    )]
    pub debug: bool,
    #[arg(skip)]
    pub previously_handled_steps: HashSet<String>,
    #[arg(skip)]
    pub tmp_dir: Option<PathBuf>,
}

#[derive(Args)]
pub struct ResumeArgs {
    #[arg(
        short,
        long,
        help = "Enable interactive mode (ask confirmation before each step)"
    )]
    pub interactive: bool,
    #[arg(
        short,
        long,
        help = "Enable dry-run mode (no scripts or packages executed)"
    )]
    pub dry_run: bool,
    #[arg(
        long,
        help = "Show steps that would be skipped in dry-run mode",
        requires = "dry_run"
    )]
    pub show_skipped: bool,
    #[arg(
        long,
        help = "Show steps' environment variables (declared 'env' and resolved 'with' values)",
        requires = "dry_run"
    )]
    pub show_env: bool,
    #[arg(
        long,
        help = "Enable debug output (shows script execution time, exit codes, etc.)"
    )]
    pub debug: bool,
}

#[derive(Args)]
pub struct ListStepsArgs {
    #[arg(short, long, required = true, help = "Path to configuration YAML file")]
    pub file: String,
    #[arg(
        short,
        long = "tag",
        help = "Filter steps by tags expression, e.g. !(tag1 || tag2) && tag3"
    )]
    pub tags_expr: Option<String>,
    #[arg(short, long, help = "Plain output: list of step IDs only, no details")]
    pub plain: bool,
    #[arg(
        short,
        long,
        help = "Include all steps regardless of whether they match the current OS"
    )]
    pub all: bool,
}

#[derive(Args)]
pub struct ListTagsArgs {
    #[arg(short, long, required = true, help = "Path to configuration YAML file")]
    pub file: String,
}

#[derive(Args)]
pub struct CompletionArgs {
    #[arg(value_enum)]
    pub shell: Shell,
}

#[derive(Debug, Clone, clap::ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    #[value(name = "powershell")]
    PowerShell,
    Nushell,
}

fn normalize_path(path: &str) -> anyhow::Result<String> {
    let expanded = shellexpand::tilde(path);
    expanded.parse().context("failed to normalize file path")
}

pub trait Normalize {
    fn normalize(self) -> anyhow::Result<Self>
    where
        Self: Sized;
}

macro_rules! normalize_file {
    ($t:ty) => {
        impl Normalize for $t {
            fn normalize(self) -> anyhow::Result<Self> {
                Ok(Self {
                    file: normalize_path(&self.file)?,
                    ..self
                })
            }
        }
    };
}

normalize_file!(RunArgs);
normalize_file!(ValidateArgs);
normalize_file!(ListStepsArgs);
normalize_file!(ListTagsArgs);
