//! 登录项和适配授权互相独立。读取在取号后异步完成，较慢的旧读不能重新授予写权。
use super::{mpsc, Action, Arc, AtomicBool, Ordering, Reader};
#[cfg(windows)]
mod native;
#[cfg(windows)]
pub(crate) fn enabled() -> bool {
    native::read().is_ok_and(|facts| facts.state == "on")
}

#[derive(Debug, PartialEq, Eq)]
struct Facts {
    state: &'static str,
    marker: Option<[u8; 12]>,
}

#[cfg(any(windows, test))]
impl Facts {
    fn inspect(marker: Option<[u8; 12]>, exact: Option<bool>) -> Result<Self, &'static str> {
        let state = match marker.map(|m| u32::from_le_bytes(m[..4].try_into().unwrap())) {
            Some(3 | 7) => "blocked",
            Some(2 | 6) | None => match exact {
                None => "off",
                Some(true) => "on",
                Some(false) => "other",
            },
            _ => return Err("unavailable"),
        };
        Ok(Self { state, marker })
    }
}

#[derive(Default)]
pub(super) struct Revisions {
    number: Option<u32>,
    exhausted: bool,
    valid: Arc<AtomicBool>,
    ticket: Option<Ticket>,
}

pub(super) struct Ticket {
    page: Arc<AtomicBool>,
    generation: u64,
    valid: Arc<AtomicBool>,
    facts: Facts,
    #[cfg(windows)]
    confirmed: bool,
}

impl Revisions {
    fn advance(&mut self) -> Option<u32> {
        self.valid.store(false, Ordering::Release);
        self.ticket = None;
        if !self.exhausted {
            self.number = self.number.unwrap_or_default().checked_add(1);
            self.exhausted = self.number.is_none();
        }
        self.valid = Arc::new(AtomicBool::new(!self.exhausted));
        self.number
    }

    pub(super) fn claim(
        &mut self,
        action: Action,
        live: &Arc<AtomicBool>,
        generation: u64,
    ) -> Result<Option<Ticket>, &'static str> {
        let Action::Login(enabled, revision) = action else {
            return Ok(None);
        };
        let ticket = self.ticket.as_ref().ok_or("conflict")?;
        if self.number != Some(revision)
            || !Arc::ptr_eq(&ticket.page, live)
            || ticket.generation != generation
            || ticket.facts.state != if enabled { "off" } else { "on" }
        {
            return Err("conflict");
        }
        Ok(self.ticket.take())
    }
}

impl Reader {
    pub fn request_login(
        &self,
        enabled: bool,
        revision: u32,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |_| Some(Action::Login(enabled, revision)))
    }

    #[cfg(windows)]
    pub fn begin_login(
        &self,
        live: Arc<AtomicBool>,
    ) -> Option<impl FnOnce() -> Option<(&'static str, Option<u32>)> + Send + 'static> {
        let finish = self.reserve_login(live)?;
        Some(move || finish(native::read().ok()?))
    }

    fn reserve_login(
        &self,
        live: Arc<AtomicBool>,
    ) -> Option<impl FnOnce(Facts) -> Option<(&'static str, Option<u32>)> + Send + 'static> {
        let reader = self.clone();
        let mut route = self.route.0.lock().ok()?;
        let binding = route.as_mut()?;
        let revision = binding.login.advance()?;
        let valid = binding.login.valid.clone();
        let generation = binding.generation.load(Ordering::Acquire);
        if reader.mode() == "unavailable" {
            return None;
        }
        Some(move |facts: Facts| {
            let mut route = reader.route.0.lock().ok()?;
            let binding = route.as_mut()?;
            if !Arc::ptr_eq(&valid, &binding.login.valid)
                || !live.load(Ordering::Acquire)
                || generation != binding.generation.load(Ordering::Acquire)
                || reader.mode() == "unavailable"
            {
                return None;
            }
            let state = facts.state;
            if !matches!(state, "off" | "on") {
                return Some((state, None));
            }
            binding.login.ticket = Some(Ticket {
                page: live,
                generation,
                valid,
                facts,
                #[cfg(windows)]
                confirmed: false,
            });
            Some((state, Some(revision)))
        })
    }
}

#[cfg(any(test, windows))]
impl super::Request {
    fn verify_login(&self, generation: u64, facts: &Facts) -> Result<(), &'static str> {
        self.current(generation)?;
        let ticket = self.login.as_ref().ok_or("conflict")?;
        if ticket.valid.load(Ordering::Acquire) && &ticket.facts == facts {
            Ok(())
        } else {
            Err("conflict")
        }
    }

    #[cfg(windows)]
    pub(crate) fn before_login_confirmation(&self, generation: u64) -> Result<(), &'static str> {
        self.verify_login(generation, &native::read()?)
    }

    #[cfg(windows)]
    pub(crate) fn confirm_login(&mut self) -> Result<(), &'static str> {
        self.login.as_mut().ok_or("conflict")?.confirmed = true;
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn commit_login(&self, generation: &super::AtomicU64) -> Result<(), &'static str> {
        let Action::Login(enabled, _) = self.action else {
            return Err("conflict");
        };
        if !self.login.as_ref().is_some_and(|ticket| ticket.confirmed) {
            return Err("conflict");
        }
        native::change(enabled, |facts| {
            self.verify_login(generation.load(Ordering::Acquire), facts)
        })?;
        self.current(generation.load(Ordering::Acquire))
            .map_err(|_| "unavailable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::{channel, Mode};

    fn page() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(true))
    }

    fn off() -> Facts {
        Facts::inspect(None, None).unwrap()
    }

    #[test]
    fn system_block_precedes_absence_and_unknown_is_not_permission() {
        assert_eq!(off().state, "off");
        assert_eq!(Facts::inspect(None, Some(true)).unwrap().state, "on");
        assert_eq!(Facts::inspect(None, Some(false)).unwrap().state, "other");
        let mut marker = [0; 12];
        for flag in [3, 7] {
            marker[0] = flag;
            for value in [None, Some(true), Some(false)] {
                assert_eq!(
                    Facts::inspect(Some(marker), value).unwrap().state,
                    "blocked"
                );
            }
        }
        marker[0] = 4;
        assert_eq!(Facts::inspect(Some(marker), None), Err("unavailable"));
    }

    #[test]
    fn reads_do_not_reorder_or_wrap_and_request_is_page_bound_and_single_use() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Paused), false);
        let live = page();
        let old = reader.reserve_login(live.clone()).unwrap();
        let now = reader.reserve_login(live.clone()).unwrap();
        assert_eq!(now(off()), Some(("off", Some(2))));
        assert_eq!(old(off()), None);
        for (enable, rev, doc) in [
            (true, 1, live.clone()),
            (true, 2, page()),
            (false, 2, live.clone()),
        ] {
            assert_eq!(
                reader.request_login(enable, rev, doc).unwrap_err(),
                "conflict"
            );
        }
        let reply = reader.request_login(true, 2, live.clone()).unwrap();
        let req = route.take().unwrap();
        assert_eq!(
            reader.request_pause(false, live.clone()).unwrap_err(),
            "conflict"
        );
        assert_eq!(req.verify_login(0, &off()), Ok(()));
        assert_eq!(req.verify_login(1, &off()), Err("conflict"));
        let mut changed = [0; 12];
        changed[0] = 2;
        assert_eq!(
            req.verify_login(0, &Facts::inspect(Some(changed), None).unwrap()),
            Err("conflict")
        );
        req.finish("cancelled");
        assert_eq!(reply.recv().unwrap(), "cancelled");
        assert_eq!(
            reader.request_login(true, 2, live.clone()).unwrap_err(),
            "conflict"
        );
        route.0.lock().unwrap().as_mut().unwrap().login.number = Some(u32::MAX - 1);
        let last = reader.reserve_login(live.clone()).unwrap();
        assert_eq!(last(off()), Some(("off", Some(u32::MAX))));
        assert!(reader.reserve_login(live.clone()).is_none());
        assert!(reader.reserve_login(live).is_none());
    }

    #[test]
    fn fresh_read_closed_page_or_disconnect_supersedes_confirmation() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Manual), false);
        let live = page();
        let on = Facts::inspect(None, Some(true)).unwrap();
        reader.reserve_login(live.clone()).unwrap()(Facts::inspect(None, Some(true)).unwrap());
        let _reply = reader.request_login(false, 1, live.clone()).unwrap();
        let req = route.take().unwrap();
        assert_eq!(req.verify_login(0, &on), Ok(()));
        assert_eq!(req.verify_login(0, &off()), Err("conflict"));
        let _read = reader.reserve_login(live.clone()).unwrap();
        assert_eq!(req.verify_login(0, &on), Err("conflict"));
        live.store(false, Ordering::Release);
        assert_eq!(req.verify_login(0, &on), Err("unavailable"));
        drop(req);
        let next = page();
        reader.reserve_login(next.clone()).unwrap()(off());
        let _reply = reader.request_login(true, 3, next).unwrap();
        let req = route.take().unwrap();
        route.disconnect();
        assert_eq!(req.verify_login(0, &off()), Err("unavailable"));
    }
}
