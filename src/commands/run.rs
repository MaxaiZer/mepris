use super::utils::{RunInfo, RunStateSaver, check_env, load_env};
use crate::commands::utils::filters::StepFilter::{
    ByIds, ByOs, ByPreviousRunState, ByTags, ByWhenScript,
};
use crate::commands::utils::filters::{
    ExcludedStep, ExcludedStepVecExt, FilterConfig, StepFilter, filter_steps,
};
use crate::commands::utils::sort::toposort_steps;
use crate::config::{StepSelectionReason, ValidationMode};
use crate::runner::dry::StepRun;
use crate::runner::script_checker::DefaultScriptChecker;
use crate::runner::{CliInteractor, Interactor, StepCompletedResult};
use crate::{
    cli::RunArgs,
    config,
    config::Step,
    runner::{self, dry},
    system::os_info::OS_INFO,
    utils,
};
use anyhow::{Result, bail};
use colored::Colorize;
use std::collections::HashSet;
use std::io::{BufReader, Write, stdin};
use std::path::Path;
use tracing::{debug, info, warn};

const SELECTED_STEP_MARKER: &str = "🟢";

impl From<&RunArgs> for FilterConfig {
    fn from(args: &RunArgs) -> Self {
        let mut conf = FilterConfig::new()
            .apply_when()
            .apply_os(OS_INFO.clone())
            .apply_ids(args.steps.clone())
            .apply_previously_run_ids(
                args.previously_handled_steps
                    .iter()
                    .cloned()
                    .collect::<Vec<String>>()
                    .clone(),
            );

        if let Some(tags_expr) = args.tags_expr.as_ref() {
            conf = conf.apply_tags(tags_expr.clone());
        }
        conf
    }
}

pub fn handle(args: RunArgs, out: &mut impl Write) -> Result<()> {
    let mut state_saver = RunStateSaver {
        file: utils::file::get_absolute_path(&args.file, None)?
            .to_str()
            .unwrap()
            .to_string(),
        tags_expr: args.tags_expr.clone(),
        selected_steps: args.steps.clone(),
        previously_handled_steps: args.previously_handled_steps.clone(),
        tmp_dir: None,
    };
    let mut script_checker = DefaultScriptChecker::new();
    let interactor: Option<&mut dyn Interactor> = if args.interactive {
        Some(&mut CliInteractor::new(BufReader::new(stdin())))
    } else {
        None
    };

    load_env(&args.file)?;

    if args.tmp_dir.is_none() && !args.dry_run {
        remove_stale_tmp_dir();
    }

    let run_ctx = match args.tmp_dir.as_deref() {
        Some(path) => match runner::context::RunContext::reuse(path)? {
            Some(ctx) => {
                debug!("MEPRIS_TMP_DIR (reused): {}", ctx.tmp_dir().display());
                ctx
            }
            None => {
                warn!(
                    "previous temp directory {} is no longer available; creating a new one",
                    path.display()
                );
                runner::context::RunContext::new()?
            }
        },
        None => runner::context::RunContext::new()?,
    };
    state_saver.tmp_dir = Some(run_ctx.tmp_dir().to_string_lossy().into_owned());
    debug!("MEPRIS_TMP_DIR: {}", run_ctx.tmp_dir().display());

    let steps = config::load_steps(&args.file, ValidationMode::Full)?;
    if steps.is_empty() {
        bail!("The file doesn't contain any steps");
    }

    let filter_result = filter_steps(&steps, &FilterConfig::from(&args), Some(&run_ctx))?;

    if filter_result.filtered_steps.is_empty() && !args.dry_run {
        info!("ℹ️ No steps match the selected filters or current environment");
        return Ok(());
    }

    check_env(&filter_result.filtered_steps)?;

    let steps = toposort_steps(&filter_result, &OS_INFO, Some(&run_ctx))?;

    let params = runner::RunParameters {
        source_file_path: state_saver.file.clone().into(),
        dry_run: args.dry_run,
    };

    let dry_run_plan = match runner::run(
        &steps[..],
        &params,
        &state_saver,
        &mut script_checker,
        interactor,
        out,
        Some(&run_ctx),
    ) {
        Ok(plan) => {
            if !args.dry_run {
                if run_completed() {
                    if let Err(err) = run_ctx.cleanup() {
                        warn!("{err:#}");
                    }
                } else {
                    run_ctx.keep();
                }
            }
            plan
        }
        Err(err) => {
            if !args.dry_run {
                run_ctx.keep();
            }
            return Err(err);
        }
    };

    if args.dry_run
        && let Some(dry_run_plan) = dry_run_plan
    {
        // excluded steps (depends on filter) may be pulled in as dependencies after toposort and should not be shown as skipped
        let steps_to_run_ids = steps
            .iter()
            .map(|s| s.id.clone())
            .collect::<HashSet<String>>();
        let excluded_steps = filter_result
            .excluded_steps()
            .iter()
            .filter(|s| !steps_to_run_ids.contains(&s.step.id))
            .cloned()
            .collect::<Vec<&ExcludedStep>>();

        print_dry_run_info(
            &excluded_steps,
            &dry_run_plan,
            args.show_skipped,
            args.show_env,
            out,
        )?;
    }
    Ok(())
}

fn run_completed() -> bool {
    crate::runner::state::get::<RunInfo>().is_ok_and(|info| info.completed)
}

fn remove_stale_tmp_dir() {
    let Ok(info) = crate::runner::state::get::<RunInfo>() else {
        return;
    };
    let Some(path) = info.tmp_dir else {
        return;
    };

    if let Err(err) = runner::context::RunContext::remove_managed(Path::new(&path)) {
        warn!("{err:#}");
    }
}

fn print_dry_run_info(
    excluded_steps: &[&ExcludedStep],
    dry_run_plan: &dry::RunPlan,
    show_skipped: bool,
    show_env: bool,
    out: &mut impl Write,
) -> Result<()> {
    let has_pulled_dependencies = dry_run_plan
        .steps_to_run
        .iter()
        .any(|step| step.selection_reason == StepSelectionReason::Dependency);
    let mut previous_source_file = "";

    if has_pulled_dependencies {
        writeln!(
            out,
            "Legend: {SELECTED_STEP_MARKER} - selected; unmarked - pulled dependency"
        )?;
        writeln!(out)?;
    }

    for step in &dry_run_plan.steps_to_run {
        let step_extra_info = step_extra_info(step, &dry_run_plan.steps_to_run);
        let mut details = if step_extra_info.is_empty() {
            String::new()
        } else {
            format!(" {step_extra_info}")
        };
        if has_pulled_dependencies && step.selection_reason != StepSelectionReason::Dependency {
            details.push(' ');
            details.push_str(SELECTED_STEP_MARKER);
        }

        let cur_source_file = Path::new(&step.source_file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap();
        if cur_source_file != previous_source_file {
            if !previous_source_file.is_empty() {
                writeln!(out)?;
            }
            writeln!(out, "From {}:", cur_source_file)?;
            previous_source_file = cur_source_file;
        }

        let step_id = step.id.as_str();

        if step.step_completed_result == StepCompletedResult::Completed {
            writeln!(out, "  ✅ Step {} completed{}", step_id.cyan(), details)?;
            print_env_info(step, show_env, out)?;
            continue;
        }

        if step.step_completed_result == StepCompletedResult::HasScriptWithoutCheck {
            if step.packages_to_install.is_empty() {
                writeln!(
                    out,
                    "  ❔ Step {}: no check-script; step would run{}",
                    step_id.cyan(),
                    details,
                )?;
            } else {
                writeln!(
                    out,
                    "  ❔ Step {}: all packages installed, but no check-script; step would still run{}",
                    step_id.cyan(),
                    details,
                )?;
            }

            print_env_info(step, show_env, out)?;
            print_shells_info(step, out)?;
            continue;
        }

        writeln!(out, "  🚀 Would run step {}{}", step_id.cyan(), details,)?;

        print_env_info(step, show_env, out)?;
        print_packages_info(step, out)?;
        print_shells_info(step, out)?;
    }

    if dry_run_plan.steps_to_run.is_empty() {
        writeln!(out, "❌ No steps would be run")?;
    }

    if show_skipped {
        print_excluded(excluded_steps, !dry_run_plan.steps_to_run.is_empty(), out)?;
    }

    Ok(())
}

fn print_env_info(step: &StepRun, show_env: bool, out: &mut impl Write) -> Result<()> {
    if !show_env {
        return Ok(());
    }

    let indent = "     ";
    let values_indent = format!("{indent}      ");

    for (i, env_value) in step.env.iter().enumerate() {
        let label = if i == 0 {
            format!("{indent}env:  ")
        } else {
            values_indent.clone()
        };
        writeln!(out, "{label}{env_value}")?;
    }

    for (i, (name, value)) in step.with_values.iter().enumerate() {
        let label = if i == 0 {
            format!("{indent}with: ")
        } else {
            values_indent.clone()
        };
        writeln!(out, "{label}{name}={value}")?;
    }

    Ok(())
}

fn print_packages_info(step: &StepRun, out: &mut impl Write) -> Result<()> {
    if step.packages_to_install.is_empty() {
        return Ok(());
    }

    let get_pkgs = |installed: bool| {
        step.packages_to_install
            .iter()
            .filter(|p| p.installed == installed)
            .map(|p| p.to_string())
            .collect::<Vec<String>>()
            .join(", ")
    };
    let mut installed_packages = get_pkgs(true);
    let mut not_installed_packages = get_pkgs(false);

    if !installed_packages.is_empty() {
        installed_packages =
            "Already installed ".to_owned().green().to_string() + &installed_packages;
        if !not_installed_packages.is_empty() {
            installed_packages += ",";
        }
    }
    if !not_installed_packages.is_empty() {
        not_installed_packages =
            "Would install packages ".to_owned().yellow().to_string() + &not_installed_packages;
        if !installed_packages.is_empty() {
            not_installed_packages =
                " ".to_owned() + &not_installed_packages.replace("Would", "would");
        }
    }

    let manager_info = &step.package_manager.as_ref().unwrap();

    let info = format!(
        "  📦 {}{} ({})",
        installed_packages, not_installed_packages, manager_info.name
    );
    writeln!(out, "{}", info)?;

    if !manager_info.installed {
        writeln!(
            out,
            "  {} Step '{}' uses package manager that is not currently available. Make sure it's installed in the previous steps",
            step.id,
            "Warning:".yellow(),
        )?;
    }
    Ok(())
}

fn print_shells_info(step: &StepRun, out: &mut impl Write) -> Result<()> {
    if !step.missing_shells.is_empty() {
        let shells = step.missing_shells.join(", ");
        writeln!(
            out,
            "  {} Step '{}' uses shell(s) that are not currently available. Make sure they are installed in the previous steps: {shells}",
            step.id,
            "Warning:".yellow(),
        )?;
    }
    Ok(())
}

fn print_excluded<'a>(
    excluded_steps: &'a [&'a ExcludedStep],
    has_steps_to_run: bool,
    out: &mut impl Write,
) -> Result<()> {
    let excluded_steps: Vec<&ExcludedStep> = excluded_steps
        .iter()
        .filter(|step| {
            !step.failed_filters.contains(&ByIds)
                || step.failed_filters.contains(&ByPreviousRunState)
        })
        .copied()
        .collect();
    if !excluded_steps.is_empty() && has_steps_to_run {
        writeln!(out)?;
    }

    let excluded_steps = print_excluded_by_filter(
        &excluded_steps,
        ByPreviousRunState,
        "⏭️ Skipped steps: already completed in previous run",
        out,
    )?;
    let excluded_steps = print_excluded_by_filter(
        &excluded_steps,
        ByTags,
        "⏭️ Skipped steps due to tag mismatch",
        out,
    )?;
    let excluded_steps = print_excluded_by_filter(
        &excluded_steps,
        ByOs,
        "⏭️ Skipped steps due to OS mismatch",
        out,
    )?;
    let _ = print_excluded_by_filter(
        &excluded_steps,
        ByWhenScript,
        "⏭️ Skipped steps due to failed when-script",
        out,
    )?;
    Ok(())
}

fn print_excluded_by_filter<'a>(
    excluded_steps: &'a [&'a ExcludedStep],
    filter: StepFilter,
    msg: &str,
    out: &mut impl Write,
) -> Result<Vec<&'a ExcludedStep<'a>>> {
    let by_filter = excluded_steps.excluded_by(filter);
    if !by_filter.is_empty() {
        writeln!(out, "{}: {}", msg, to_ids(&by_filter))?;
    }
    Ok(excluded_steps.not_excluded_by(filter))
}

fn step_extra_info(step: &StepRun, steps: &[StepRun]) -> String {
    let mut dependency_of_info = String::new();
    let mut dependencies_info = String::new();

    if !step.dependency_of.is_empty() {
        dependency_of_info = "dependency of ".to_string() + &step.dependency_of.join(", ") + ""
    }

    if !step.dependencies.is_empty() {
        let pending = steps
            .iter()
            .filter(|s| {
                step.dependencies.contains(&s.id)
                    && s.step_completed_result != StepCompletedResult::Completed
            })
            .map(|s| s.id.clone())
            .collect::<Vec<String>>();

        if !pending.is_empty() {
            dependencies_info = "pending steps: ".to_string() + &pending.join(", ") + ""
        }
    }

    let all_info = match (dependency_of_info.is_empty(), dependencies_info.is_empty()) {
        (true, true) => return "".to_owned(),
        (true, false) => dependencies_info.to_string(),
        (false, true) => dependency_of_info.to_string(),
        (false, false) => format!("{}, {}", dependency_of_info, dependencies_info),
    };

    "(".to_owned() + &all_info + ")"
}

fn to_ids(steps: &[&Step]) -> String {
    steps
        .iter()
        .map(|s| s.id.as_str())
        .collect::<Vec<&str>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Script;
    use crate::config::expr::Expr;
    use crate::runner::StepCompletedResult;
    use crate::runner::dry::{EnvValue, PackageInfo, PackageManagerInfo, RunPlan, StepRun};
    use crate::system::os_info::{OsInfo, Platform};
    use std::collections::BTreeMap;
    use std::io::Cursor;

    fn create_step_run(
        id: &str,
        completed_result: StepCompletedResult,
        selection_reason: StepSelectionReason,
    ) -> StepRun {
        StepRun {
            id: id.to_string(),
            source_file: "test.yaml".to_string(),
            step_completed_result: completed_result,
            selection_reason,
            ..Default::default()
        }
    }

    fn create_os_info() -> OsInfo {
        OsInfo {
            platform: Platform::Linux,
            id: None,
            id_like: vec![],
        }
    }
    #[test]
    fn test_print_info_with_tags_exclusion() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                tags: vec!["tag".to_string()],
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_tags("tag".to_string()),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps due to tag mismatch: step1, step2"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_with_os_exclusion() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                os: Some(Expr::Var("windows".to_string())),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                os: Some(Expr::Var("windows".to_string())),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new().apply_os(os_info).apply_when(),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(output_str.contains("⏭️ Skipped steps due to OS mismatch: step1, step2"));
    }

    #[test]
    fn test_print_info_with_when_script_exclusion() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                when_script: Some(Script {
                    shell: None,
                    code: "exit 1".to_string(),
                }),
                source_file: "/test.yaml".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                when_script: Some(Script {
                    shell: None,
                    code: "exit 1".to_string(),
                }),
                source_file: "/test.yaml".to_string(),
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new().apply_os(os_info).apply_when(),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(output_str.contains("⏭️ Skipped steps due to failed when-script: step1, step2"));
    }

    #[test]
    fn test_print_info_tags_and_os() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                tags: vec!["tag".to_string()],
                os: Some(Expr::Var("windows".to_string())),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                tags: vec!["tag".to_string()],
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_tags("tag".to_string()),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps due to tag mismatch: step1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to OS mismatch: step2"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_tags_os_when() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                tags: vec!["tag".to_string()],
                when_script: Some(Script {
                    shell: None,
                    code: "exit 1".to_string(),
                }),
                source_file: "/test.yaml".to_string(),
                ..Default::default()
            },
            Step {
                id: "step4".to_string(),
                tags: vec!["tag".to_string()],
                os: Some(Expr::Var("windows".to_string())),
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_tags("tag".to_string()),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step4",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps due to tag mismatch: step1, step2"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to OS mismatch: step4"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to failed when-script: step3"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_all_filters() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                tags: vec!["tag".to_string()],
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                tags: vec!["tag".to_string()],
                os: Some(Expr::Var("windows".to_string())),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                tags: vec!["tag".to_string()],
                when_script: Some(Script {
                    shell: None,
                    code: "exit 1".to_string(),
                }),
                source_file: "/test.yaml".to_string(),
                ..Default::default()
            },
            Step {
                id: "step4".to_string(),
                ..Default::default()
            },
            Step {
                id: "step5".to_string(),
                tags: vec!["tag".to_string()],
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_tags("tag".to_string())
                .apply_previously_run_ids(vec!["step1".to_string()]),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step5",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps due to tag mismatch: step4"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to OS mismatch: step2"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to failed when-script: step3"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps: already completed in previous run: step1"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_excludes_by_ids() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_ids(vec!["step3".to_string()]),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            !output_str.contains("step1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            !output_str.contains("step2"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_previously_completed_step_pulled_in_by_selection() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step3".to_string(),
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_ids(vec!["step3".to_string()])
                .apply_previously_run_ids(vec!["step1".to_string()]),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step3",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps: already completed in previous run: step1"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_previously_completed_step_takes_priority_over_tag_mismatch() {
        let mut output = Cursor::new(Vec::new());
        let steps = [
            Step {
                id: "step1".to_string(),
                ..Default::default()
            },
            Step {
                id: "step2".to_string(),
                tags: vec!["tag".to_string()],
                ..Default::default()
            },
        ];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new()
                .apply_os(os_info)
                .apply_when()
                .apply_tags("tag".to_string())
                .apply_previously_run_ids(vec!["step1".to_string()]),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step2",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("⏭️ Skipped steps: already completed in previous run: step1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            !output_str.contains("tag mismatch"),
            "already-completed 'step1' must not be reported as tag-mismatched. Output was:\n{output_str}"
        );
    }

    #[test]
    fn test_print_info_empty_excluded_steps() {
        let mut output = Cursor::new(Vec::new());
        let steps = [Step {
            id: "step1".to_string(),
            ..Default::default()
        }];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new().apply_os(os_info).apply_when(),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step1",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            !output_str.contains("⏭️"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_no_steps_to_run() {
        let mut output = Cursor::new(Vec::new());
        let steps = [Step {
            id: "step1".to_string(),
            os: Some(Expr::Var("windows".to_string())),
            ..Default::default()
        }];
        let os_info = create_os_info();

        let filter_res = filter_steps(
            &steps,
            &FilterConfig::new().apply_os(os_info).apply_when(),
            None,
        )
        .unwrap();
        let dry_run_plan = RunPlan {
            steps_to_run: vec![],
        };

        print_dry_run_info(
            &filter_res.excluded_steps(),
            &dry_run_plan,
            true,
            false,
            &mut output,
        )
        .unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("❌ No steps would be run"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("⏭️ Skipped steps due to OS mismatch: step1"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_with_dependencies() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![
                create_step_run(
                    "dep1",
                    StepCompletedResult::Completed,
                    StepSelectionReason::Dependency,
                ),
                create_step_run(
                    "step1",
                    StepCompletedResult::HasScriptWithoutCheck,
                    StepSelectionReason::MatchedFilter,
                ),
            ],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(output_str.contains(&format!(
            "Legend: {SELECTED_STEP_MARKER} - selected; unmarked - pulled dependency"
        )));
        assert!(!output_str.contains("[PULLED DEPENDENCIES]"));
        assert!(!output_str.contains("[SELECTED STEPS]"));

        let dep_line = output_str
            .lines()
            .find(|line| line.contains("Step dep1 completed"))
            .expect("missing dependency step line");
        assert!(
            !dep_line.contains(SELECTED_STEP_MARKER),
            "dependency must be unmarked: {dep_line}"
        );

        let selected_line = output_str
            .lines()
            .find(|line| line.contains("Step step1"))
            .expect("missing selected step line");
        assert!(
            selected_line.ends_with(SELECTED_STEP_MARKER),
            "selected step must be marked: {selected_line}"
        );
    }

    #[test]
    fn test_print_info_dependencies_marker_with_interleaved_order() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![
                create_step_run(
                    "a",
                    StepCompletedResult::HasScriptWithoutCheck,
                    StepSelectionReason::MatchedFilter,
                ),
                StepRun {
                    id: "b".to_string(),
                    source_file: "test.yaml".to_string(),
                    step_completed_result: StepCompletedResult::HasScriptWithoutCheck,
                    selection_reason: StepSelectionReason::Dependency,
                    dependency_of: vec!["c".to_string()],
                    ..Default::default()
                },
                create_step_run(
                    "c",
                    StepCompletedResult::HasScriptWithoutCheck,
                    StepSelectionReason::MatchedFilter,
                ),
            ],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(output_str.contains(&format!(
            "Legend: {SELECTED_STEP_MARKER} - selected; unmarked - pulled dependency"
        )));
        assert!(!output_str.contains("[PULLED DEPENDENCIES]"));
        assert!(!output_str.contains("[SELECTED STEPS]"));

        let step_a = output_str
            .lines()
            .find(|line| line.contains("Step a"))
            .expect("missing step a line");
        assert!(
            step_a.ends_with(SELECTED_STEP_MARKER),
            "step a must be marked: {step_a}"
        );

        let step_b = output_str
            .lines()
            .find(|line| line.contains("Step b"))
            .expect("missing step b line");
        assert!(
            !step_b.contains(SELECTED_STEP_MARKER),
            "dependency step b must be unmarked: {step_b}"
        );

        let step_c = output_str
            .lines()
            .find(|line| line.contains("Step c"))
            .expect("missing step c line");
        assert!(
            step_c.ends_with(SELECTED_STEP_MARKER),
            "step c must be marked: {step_c}"
        );
    }

    #[test]
    fn test_print_info_no_legend_without_dependencies() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step1",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(!output_str.contains("Legend:"));
        assert!(!output_str.contains(SELECTED_STEP_MARKER));
    }

    #[test]
    fn test_print_info_step_with_pending_steps() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![
                StepRun {
                    id: "step1".to_string(),
                    source_file: "/test.yaml".to_string(),
                    step_completed_result: StepCompletedResult::NotInstalledPackageManager,
                    dependencies: vec![],
                    dependency_of: vec!["step2".to_string()],
                    ..Default::default()
                },
                StepRun {
                    id: "step2".to_string(),
                    source_file: "/test.yaml".to_string(),
                    dependencies: vec!["step1".to_string()],
                    ..Default::default()
                },
            ],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, true, false, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(output_str.contains("dependency of step2"));
        assert!(output_str.contains("pending steps: step1"));
    }

    #[test]
    fn test_print_info_completed_step() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step1",
                StepCompletedResult::Completed,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(
            output_str.contains("✅ Step step1 completed"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_step_without_check_script() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps_ref: Vec<&ExcludedStep> = vec![];
        let mut step_run = create_step_run(
            "step1",
            StepCompletedResult::HasScriptWithoutCheck,
            StepSelectionReason::MatchedFilter,
        );
        step_run.packages_to_install = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![step_run],
        };

        print_dry_run_info(&excluded_steps_ref, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(
            output_str.contains("❔ Step step1: no check-script; step would run"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_with_packages_to_install() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps_ref: Vec<&ExcludedStep> = vec![];
        let mut step_run = create_step_run(
            "step1",
            StepCompletedResult::NotInstalledPackages(vec!["pkg2".to_string()]),
            StepSelectionReason::MatchedFilter,
        );
        step_run.packages_to_install = vec![
            PackageInfo {
                name: "pkg1".to_string(),
                use_alias: false,
                installed: true,
            },
            PackageInfo {
                name: "pkg2".to_string(),
                use_alias: false,
                installed: false,
            },
        ];
        step_run.package_manager = Some(PackageManagerInfo {
            name: "apt".to_string(),
            installed: true,
        });
        let dry_run_plan = RunPlan {
            steps_to_run: vec![step_run],
        };

        print_dry_run_info(&excluded_steps_ref, &dry_run_plan, true, false, &mut output).unwrap();

        let clean = strip_ansi_escapes::strip(output.into_inner());
        let output_str = String::from_utf8(clean).unwrap();
        assert!(
            output_str.contains("Would run step step1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("Already installed pkg1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("would install packages pkg2"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("apt"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_with_missing_shells() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps_ref: Vec<&ExcludedStep> = vec![];
        let mut step_run = create_step_run(
            "step1",
            StepCompletedResult::HasScriptWithoutCheck,
            StepSelectionReason::MatchedFilter,
        );
        step_run.missing_shells = vec!["fish".to_string(), "zsh".to_string()];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![step_run],
        };

        print_dry_run_info(&excluded_steps_ref, &dry_run_plan, true, false, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("fish, zsh"),
            "unexpected output: \n{}",
            output_str
        );
    }

    fn create_step_run_with_env(
        env: Vec<EnvValue>,
        with_values: BTreeMap<String, String>,
    ) -> StepRun {
        StepRun {
            env,
            with_values,
            ..create_step_run(
                "step1",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )
        }
    }

    #[test]
    fn test_print_info_env_info_hidden_without_flag() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run_with_env(
                vec![EnvValue {
                    name: "PATH1".to_string(),
                    value: Some("value1".to_string()),
                }],
                BTreeMap::from([("A".to_string(), "a".to_string())]),
            )],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, false, false, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            !output_str.contains("env:") && !output_str.contains("with:"),
            "unexpected output: \n{}",
            output_str
        );
        assert_eq!(
            output_str.lines().count(),
            2,
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_env_info_with_flag() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run_with_env(
                vec![
                    EnvValue {
                        name: "PATH1".to_string(),
                        value: Some("value1".to_string()),
                    },
                    EnvValue {
                        name: "PATH2".to_string(),
                        value: None,
                    },
                ],
                BTreeMap::from([
                    ("A".to_string(), "a".to_string()),
                    ("B".to_string(), "b".to_string()),
                ]),
            )],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, false, true, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("     env:  PATH1=value1"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("\n           PATH2=<not set>"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("     with: A=a"),
            "unexpected output: \n{}",
            output_str
        );
        assert!(
            output_str.contains("\n           B=b"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_env_info_shown_for_completed_step() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let mut step_run = create_step_run(
            "step1",
            StepCompletedResult::Completed,
            StepSelectionReason::MatchedFilter,
        );
        step_run.with_values =
            BTreeMap::from([("PATH_NOTLIKE".to_string(), "*base-sco*".to_string())]);
        let dry_run_plan = RunPlan {
            steps_to_run: vec![step_run],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, false, true, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert!(
            output_str.contains("     with: PATH_NOTLIKE=*base-sco*"),
            "unexpected output: \n{}",
            output_str
        );
    }

    #[test]
    fn test_print_info_env_info_omitted_when_empty() {
        let mut output = Cursor::new(Vec::new());
        let excluded_steps: Vec<&ExcludedStep> = vec![];
        let dry_run_plan = RunPlan {
            steps_to_run: vec![create_step_run(
                "step1",
                StepCompletedResult::HasScriptWithoutCheck,
                StepSelectionReason::MatchedFilter,
            )],
        };

        print_dry_run_info(&excluded_steps, &dry_run_plan, false, true, &mut output).unwrap();

        let output_str = String::from_utf8(output.into_inner()).unwrap();
        assert_eq!(
            output_str.lines().count(),
            2,
            "unexpected output: \n{}",
            output_str
        );
    }
}
