use crate::config::StepSelectionReason;
use crate::logging::EventType;
use crate::runner::context::RunContext;
use crate::runner::{Step, StepCompletedResult};
use crate::system::shell::is_shell_available;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

use tracing::debug;

#[derive(Debug, Default)]
pub struct StepRun {
    pub id: String,
    pub source_file: String,
    pub step_completed_result: StepCompletedResult,
    pub missing_shells: Vec<String>,
    pub package_manager: Option<PackageManagerInfo>,
    pub packages_to_install: Vec<PackageInfo>,
    pub selection_reason: StepSelectionReason,
    pub dependencies: Vec<String>,
    pub dependency_of: Vec<String>,
    pub env: Vec<EnvValue>,
    pub with_values: BTreeMap<String, String>,
}

#[derive(Debug)]
pub struct EnvValue {
    pub name: String,
    pub value: Option<String>,
}

impl fmt::Display for EnvValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}={}",
            self.name,
            self.value.as_deref().unwrap_or("<not set>")
        )
    }
}

#[derive(Debug)]
pub struct PackageInfo {
    pub name: String,
    pub use_alias: bool,
    pub installed: bool,
}

impl fmt::Display for PackageInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.use_alias {
            write!(f, "{} (using alias)", self.name)
        } else {
            write!(f, "{}", self.name)
        }
    }
}

#[derive(Debug)]
pub struct PackageManagerInfo {
    pub name: String,
    pub installed: bool,
}

#[derive(Debug)]
pub struct RunPlan {
    pub steps_to_run: Vec<StepRun>,
}

pub fn run(steps: &[Step], ctx: Option<&RunContext>) -> anyhow::Result<RunPlan> {
    let mut res = RunPlan {
        steps_to_run: vec![],
    };

    for step in steps {
        let step_completed_res = step.is_completed(None, ctx)?;
        let mut step_dry_run = StepRun {
            id: step.id.clone(),
            source_file: step.source_file.clone(),
            step_completed_result: step_completed_res.clone(),
            selection_reason: step.selection_reason.clone(),
            dependencies: step.dependencies.clone(),
            dependency_of: step.dependency_of.clone(),
            env: step
                .env
                .iter()
                .map(|name| EnvValue {
                    name: name.clone(),
                    value: std::env::var(name).ok(),
                })
                .collect(),
            with_values: step.with_values().cloned().unwrap_or_default(),
            ..Default::default()
        };

        if let Some(setup) = &step.package_setup {
            step_dry_run.package_manager = Some(PackageManagerInfo {
                name: setup.manager.to_string(),
                installed: setup.manager.is_available(),
            });

            let not_installed_pkgs: HashSet<String> = match &step_completed_res {
                StepCompletedResult::NotInstalledPackages(pkgs) => {
                    HashSet::from_iter(pkgs.iter().cloned())
                }
                _ => HashSet::new(),
            };

            step_dry_run.packages_to_install = setup
                .packages
                .iter()
                .map(|p| PackageInfo {
                    name: p.name.clone(),
                    use_alias: p.used_alias,
                    installed: step_completed_res
                        != StepCompletedResult::NotInstalledPackageManager
                        && !not_installed_pkgs.contains(&p.name),
                })
                .collect();
        }

        let not_available_shells = step
            .all_used_shells()
            .into_iter()
            .filter(|s| !is_shell_available(s))
            .map(|s| s.get_command())
            .collect::<Vec<&str>>();
        if !not_available_shells.is_empty() {
            step_dry_run.missing_shells =
                not_available_shells.iter().map(|s| s.to_string()).collect();
        }

        res.steps_to_run.push(step_dry_run);
    }

    debug!(event_type = %EventType::DryRunPlanGenerated.as_str());
    Ok(res)
}
