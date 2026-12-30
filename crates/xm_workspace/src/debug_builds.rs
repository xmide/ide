//! Building what is debugged: a run configuration can name a command that builds its
//! program (decision-50), and Debug starts the session once that ended well.
//!
//! The build is a run like those of configurations (see `running.rs`), with an output
//! channel of its own and listed in the Debug panel while it goes, where it can be stopped.
//! It is of the owner and the root of its configuration, under a name of its own.

use std::path::PathBuf;

use gpui::{Context, Window};
use xm_run::RunEvent;

use crate::debug_sessions::DebugCandidate;
use crate::running::Whose;
use crate::{
    BuildStep, Notification, NotificationLevel, RunConfiguration, RunStatus, Workspace, notify,
};

/// What builds the program of a debug session.
#[derive(Clone)]
pub(crate) struct DebugBuild {
    /// Who found the configuration that says it.
    pub owner: String,
    pub step: BuildStep,
}

/// What the build of the configuration called `label` is called: among the runs of its
/// root, and for the user.
pub(crate) fn build_name(label: &str) -> String {
    format!("Build {label}")
}

impl Workspace {
    /// Starts a debug session as `start_debug_session_in`, after `build` if there is one.
    ///
    /// # Errors
    /// Why not, for the user: it is being built or debugged already, or the build could not
    /// be started. A build that fails is told later.
    pub(crate) fn build_and_debug(
        &mut self,
        build: Option<DebugBuild>,
        file: PathBuf,
        root: PathBuf,
        candidate: DebugCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(build) = build else {
            return self.start_debug_session_in(file, root, candidate, window, cx);
        };
        self.check_not_debugged(&root, &candidate)?;
        let (label, name) = (candidate.1.name.clone(), build_name(&candidate.1.name));
        let status = self.run_status(&build.owner, &root, &name);
        if status.is_some_and(RunStatus::is_going) {
            return Err(format!("{label} is being built already."));
        }
        let BuildStep {
            program,
            args,
            cwd,
            env,
        } = build.step.clone();
        let step = RunConfiguration {
            id: name.clone(),
            label: name.clone(),
            program,
            args,
            cwd,
            env,
            debug: None,
        };
        self.forget_run(&build.owner, &root, &name, cx);
        let Some((serial, news)) = self.launch(&build.owner, &root, step, Whose::Build, cx) else {
            let status = self.run_status(&build.owner, &root, &name);
            let reason = match status {
                Some(RunStatus::Failed(reason)) => reason.as_str(),
                _ => "it could not be started",
            };
            return Err(format!("{label} was not built: {reason}."));
        };
        let news = cx.spawn_in(window, async move |workspace, cx| {
            while let Ok(event) = news.recv().await {
                let ended = matches!(event, RunEvent::Exited(_));
                let told = workspace.update(cx, |workspace, cx| {
                    workspace.run_event(serial, event, cx);
                });
                if told.is_err() {
                    return;
                }
                if ended {
                    break;
                }
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                // Not by its exit code alone: one that was stopped can have any.
                let status = workspace.run_status(&build.owner, &root, &name);
                match status {
                    Some(RunStatus::Exited(Some(0))) => {
                        let started =
                            workspace.start_debug_session_in(file, root, candidate, window, cx);
                        if started.is_ok() {
                            workspace.built_by(build);
                        }
                        workspace.say_debug_refusal(started, cx);
                    }
                    Some(RunStatus::Exited(_)) => {
                        let text = format!(
                            "{label} was not built, so it is not debugged. \
                             \u{201c}{name}\u{201d} in the Output panel says why."
                        );
                        let level = NotificationLevel::Error;
                        notify(Notification::new(level, "Debug", text), cx);
                    }
                    _ => {}
                }
            });
        });
        self.follow_run(serial, news);
        Ok(())
    }
}
