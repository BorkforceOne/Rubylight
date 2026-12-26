//! The host's own check of an app from the Store: whether Windows creates a copy at the PC and
//! one in Work at the same time. [`rehearse`] holds the order; the worker makes its copy the way
//! it would start the app, and the host makes the PC's as the signed-in user. Neither ever runs.

use super::super::{identity, refusal, store_apps::installed_program};
use super::service::{Answer, Operation, WorkerLink};
use super::{ApprovedApplication, LaunchTarget};
use crate::process::SuspendedCopy;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::workstation::{
    provider::ProviderSession,
    store_app::rehearsal::{Refused, Side, Stage, rehearse},
};
use std::{path::PathBuf, time::Duration};

struct BothSides<'a> {
    link: &'a WorkerLink,
    session: &'a ProviderSession,
    app: u64,
    /// The program in the installed version.
    program: PathBuf,
    /// The signed-in user, who makes the PC's copy.
    user: LaunchTarget,
    at_pc: Option<SuspendedCopy>,
    allowed: &'a dyn Fn() -> bool,
}

impl BothSides<'_> {
    fn at_pc(&mut self) -> Result<()> {
        let program = self.program.to_str().context("no path to a program")?;
        // Even a failed identity check must go through the checked end of this stage.
        let copy = self
            .at_pc
            .insert(SuspendedCopy::create(&self.user, &self.program)?);
        identity::verify_package(copy.verified_process(&self.user)?, program)
    }

    fn ask_worker(&self, hold: bool) -> Result<Answer> {
        let app = self.app;
        let request = Operation::Rehearse { app, hold };
        self.link.call(self.session, request, self.allowed)
    }
}

impl Stage for BothSides<'_> {
    type Lost = anyhow::Error;

    fn create(&mut self, side: Side) -> Result<Result<(), Refused>> {
        let status = match side {
            Side::Pc => match self.at_pc() {
                Ok(()) => return Ok(Ok(())),
                Err(error) => refusal::status(&error),
            },
            Side::Work => match self.ask_worker(true)? {
                Answer::Done => return Ok(Ok(())),
                Answer::Refused(status) => status,
                _ => bail!("the workstation worker did not answer the check"),
            },
        };
        Ok(Err(Refused { side, status }))
    }

    fn end(&mut self, side: Side) -> Result<()> {
        match side {
            Side::Pc => {
                if let Some(mut copy) = self.at_pc.take() {
                    copy.end()?;
                }
            }
            Side::Work => match self.ask_worker(false)? {
                Answer::Done => {}
                _ => bail!("the workstation worker did not end its copy"),
            },
        }
        Ok(())
    }

    fn pause(&mut self) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

impl WorkerLink {
    /// Try an app from the Store in the host's own check session, where the worker has it open.
    /// `false` is Windows' own refusal; anything that stops the try itself is an error.
    pub fn rehearse(
        &self,
        session: &ProviderSession,
        app: &ApprovedApplication,
        allowed: &dyn Fn() -> bool,
    ) -> Result<bool> {
        // Gone or updated since the session began: the worker holds another program.
        let found = installed_program(&app.program.approved)
            .ok()
            .context("the app changed during the check")?;
        let program: PathBuf = found.path().into();
        ensure!(
            found
                .into_package()
                .is_some_and(|installed| self.holds_package(app.id, &installed)),
            "the app changed during the check"
        );
        let user = LaunchTarget::owner()?;
        let refused = rehearse(&mut BothSides {
            link: self,
            session,
            app: app.id,
            program,
            user,
            at_pc: None,
            allowed,
        })?;
        if let Err(Refused { side, status }) = refused {
            tracing::warn!(
                application = app.id,
                ?side,
                status,
                "Windows does not let Work start an app from the Microsoft Store"
            );
        }
        Ok(refused.is_ok())
    }
}
