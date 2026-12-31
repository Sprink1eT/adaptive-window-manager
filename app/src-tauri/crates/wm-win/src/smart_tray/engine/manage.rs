use super::{Arc, AtomicU64, Controller, Exception, Message, Notice, Ordering, State};
use crate::tray_session::{
    control::{Action, Request},
    ExceptionActions, Mode,
};

impl Controller {
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn counter(&self) -> Arc<AtomicU64> {
        self.generation.clone()
    }

    pub fn manage(&self, mut request: Request, choice: Option<Exception>) {
        if matches!(
            request.action,
            Action::Check
                | Action::Login(..)
                | Action::Undo { .. }
                | Action::ExceptionActions
                | Action::Exceptions
                | Action::Rules
                | Action::Exclusions
        ) && choice.is_none()
        {
            let _ = self.tx.send(Message::Manage(request, None));
        } else {
            request.generation = request.generation.wrapping_add(1);
            self.send(Message::Manage(request, choice));
        }
    }
}

impl State {
    pub(super) fn check(&self, request: &Request) -> Result<(), &'static str> {
        let mode = Mode::from_state(
            !self.paused,
            self.scope.approved,
            self.layouts
                .iter()
                .any(|r| r.enabled && !self.memory.skips(&r.key)),
            self.layouts.is_empty(),
        );
        request.valid(
            self.generation.load(Ordering::Acquire),
            mode,
            self.pending.is_some()
                || self.accepted != request.generation
                || !request.scope_matches(self.scope.approved),
        )
    }

    pub(super) fn manage(
        &mut self,
        request: Request,
        choice: Option<Exception>,
    ) -> Result<(), &'static str> {
        if matches!(request.action, Action::Login(..)) {
            let result = self
                .check(&request)
                .and_then(|_| request.commit_login(&self.generation));
            // 即使写后读回失败，页面也须重新查询。不要推断授权或改变适配代次。
            (self.notify)(Notice::LoginChanged);
            request.finish(result.err().unwrap_or("settled"));
            return Ok(());
        }
        if request.action == Action::Rules {
            self.offer_rules(request);
            return Ok(());
        }
        if matches!(request.action, Action::Undo { .. }) {
            self.offer_management_undo(request);
            return Ok(());
        }
        if request.action == Action::ExceptionActions {
            let actions = self.exception_actions(&request).unwrap_or_default();
            request.finish_actions(actions);
            return Ok(());
        }
        if matches!(request.action, Action::Exceptions | Action::Exclusions) && choice.is_none() {
            match self.available(&request) {
                Ok(actions) if actions.is_empty() => request.finish("empty"),
                Ok(actions) => (self.notify)(Notice::ManagementMenu(
                    request,
                    actions,
                    std::time::Instant::now(),
                )),
                Err(error) => request.finish(error),
            }
            return Ok(());
        }
        // 空操作不占代次，不清理回执。其余消息与 Controller::send 一一对应。
        if request.action != Action::Check {
            self.accepted = self.accepted.wrapping_add(1);
        }
        let outcome = match choice {
            Some(action) => self.apply_exception(&request, action),
            None => self.apply_management(&request).map(|_| "settled"),
        };
        match outcome {
            Ok(code) | Err(code @ ("conflict" | "unavailable")) => request.finish(code),
            Err(problem) => {
                request.finish("unavailable");
                return Err(problem);
            }
        }
        Ok(())
    }

    fn apply_management(&mut self, request: &Request) -> Result<(), &'static str> {
        self.check(request)?;
        match request.action {
            Action::Check => return Ok(()),
            Action::Rules
            | Action::ExceptionActions
            | Action::Login(..)
            | Action::Exceptions
            | Action::Exclusions
            | Action::Undo { .. }
            | Action::Groups { .. }
            | Action::Hotkeys { .. } => return Err("conflict"),
            Action::Grant => {
                self.memory.ready()?;
                self.start().map_err(|_| "unavailable")?;
                self.check(request)?;
                self.scope.approved = true;
            }
            Action::Remember => return self.remember(|g| request.current(g)),
            Action::Revoke | Action::ForgetGrant => {
                if self.memory.remembered() != (request.action == Action::ForgetGrant) {
                    return Err("conflict");
                }
                return self.end_global();
            }
            Action::Pause => return self.pause_all(),
            Action::Resume => {
                self.memory.ready()?;
                if self.scope.approved || self.layouts.iter().any(|r| r.enabled) {
                    self.start().map_err(|_| "unavailable")?;
                }
                return self.restore_grant(|g| request.current(g));
            }
        }
        // refresh 同步发布新模式后才允许上层应答。
        self.refresh();
        Ok(())
    }
}

pub(super) fn visible_apps(root: &std::path::Path) -> Result<impl Fn(&str) -> bool, &'static str> {
    use crate::process_privacy::{evaluate_privacy_check, PrivacyCheckVerdict, ProcessNameQuery};
    let private = super::target::exclusions(root).map_err(|_| "unavailable")?;
    Ok(move |name: &str| {
        evaluate_privacy_check(
            &ProcessNameQuery::Resolved {
                executable_name: name.to_owned(),
            },
            &private,
        ) == PrivacyCheckVerdict::Allowed
    })
}

impl State {
    fn long_exceptions(&self) -> Result<Vec<Exception>, &'static str> {
        self.memory.ready().map_err(|_| "unavailable")?;
        let windows = super::target::verified_choices(&self.root)?;
        let public = visible_apps(&self.root)?;
        Ok(self.scope.exclusions(
            &self.layouts,
            &windows.iter().map(|w| &w.layout).collect::<Vec<_>>(),
            public,
            |key| self.memory.excluded(key),
        ))
    }

    // 在引擎线程按两份菜单的原规则各算一次。只读，不保留能直接执行的选项。
    fn exception_actions(&self, request: &Request) -> Result<ExceptionActions, &'static str> {
        self.check(request)?;
        let persistent = self.long_exceptions().ok();
        let public = visible_apps(&self.root)?;
        self.check(request)?;
        Ok(self
            .scope
            .summary(&self.layouts, public, persistent.as_deref()))
    }

    fn available(&self, request: &Request) -> Result<Vec<Exception>, &'static str> {
        self.check(request)?;
        let actions = if request.action == Action::Exclusions {
            self.long_exceptions()?
        } else {
            self.scope.actions(&self.layouts, visible_apps(&self.root)?)
        };
        self.check(request)?;
        Ok(actions)
    }

    fn apply_exception(
        &mut self,
        request: &Request,
        action: Exception,
    ) -> Result<&'static str, &'static str> {
        // 只接收原生菜单快照里的项。重读隐私名单与判断版本后才能提交。
        if !matches!(request.action, Action::Exceptions | Action::Exclusions)
            || !self.available(request)?.contains(&action)
        {
            return Err("conflict");
        }
        if request.action == Action::Exclusions {
            if !action.restore && (self.paused || !self.scope.approved) {
                return Err("conflict");
            }
            self.change_exclusion(&action.key, action.restore, |g| request.current(g))?;
            return Ok(if action.restore {
                "restored"
            } else {
                "excluded"
            });
        }
        let result = if action.restore {
            "restored"
        } else {
            "skipped"
        };
        self.check(request)?;
        self.scope.apply_verified(action, super::monotonic_ms());
        Ok(result)
    }

    // 原生首页在仅列表暂停时允许另行确认同时恢复。管理页不复用这项隐含恢复。
    pub(super) fn change_global(&mut self, yes: bool) -> Result<(), &'static str> {
        if !yes {
            return self.end_global();
        }
        self.memory.ready()?;
        if !self.scope.approved {
            let current = |state: &Self| {
                state.pending.is_none()
                    && state.generation.load(Ordering::Acquire) == state.accepted
            };
            if !current(self) {
                self.report(true);
                return Ok(());
            }
            self.start()?;
            if !current(self) {
                self.report(true);
                return Ok(());
            }
            self.paused = false;
        }
        self.scope.approved = yes;
        self.refresh();
        Ok(())
    }
}
