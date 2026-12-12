use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;

use super::{run, utils::RunInfo};
use crate::cli::{ResumeArgs, RunArgs};
use crate::runner::state;

pub fn handle(args: ResumeArgs, out: &mut impl Write) -> Result<()> {
    let state: RunInfo = match state::get() {
        Ok(state) => state,
        Err(_) => {
            writeln!(out, "Nothing to resume. Did you use the run command first?")?;
            return Ok(());
        }
    };
    if state.completed {
        writeln!(out, "Nothing to resume: last run was successful")?;
        return Ok(());
    }

    let interactive = args.interactive || state.interactive;
    let tmp_dir = state.tmp_dir.as_ref().map(PathBuf::from);

    run::handle(
        RunArgs {
            file: state.file,
            tags_expr: state.tags_expr,
            steps: state.selected_steps,
            previously_handled_steps: state.handled_steps,
            tmp_dir,
            interactive,
            dry_run: args.dry_run,
            show_skipped: args.show_skipped,
            show_env: args.show_env,
            debug: args.debug,
        },
        out,
    )
}
