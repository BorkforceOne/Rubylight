//! A presentation can only claim a window offered on this worker. The
//! supervisor transfers a new socket for every approved binding.
use super::*;

struct Feed<S: WindowSource> {
    ready: OwnedFd,
    worker: Worker<WatchedPort<WorkstationMedia>, S>,
}

pub(super) struct Video<F: WindowFactory> {
    pub factory: F,
    pub pending: LaunchQueue<F::Prepared>,
    pub file: Option<OwnedFd>,
    feeds: Vec<Feed<F::Source>>,
}

impl<F: WindowFactory> Video<F> {
    pub fn new(factory: F) -> Self {
        Self {
            factory,
            pending: LaunchQueue::default(),
            file: None,
            feeds: Vec::new(),
        }
    }
    /// Coalesce control and XDamage into a single readiness bit per feed.
    /// Once the notice has gone out, leave X alone until the host asks again.
    pub fn watch<'a>(&'a self, mut add: impl FnMut(usize, PollFd<'a>)) {
        for (i, feed) in self.feeds.iter().enumerate() {
            let mut events = PollFlags::IN;
            if let Some(source) = feed.worker.awaiting_picture() {
                if let Some(display) = F::damage_fd(source) {
                    add(i, PollFd::from_borrowed_fd(display, PollFlags::IN));
                } else {
                    events |= PollFlags::OUT;
                }
            }
            add(i, PollFd::new(&feed.ready, events));
        }
    }
    pub fn pump(&mut self, mut ready: u64, heartbeat: bool) {
        self.feeds.retain_mut(|feed| {
            let readable = ready & 1 != 0;
            ready >>= 1;
            !(readable || heartbeat) || feed.worker.pump().is_ok()
        });
    }
    pub fn fence(&mut self) -> Result<()> {
        for feed in &mut self.feeds {
            checked(feed.worker.fence())?;
        }
        self.pending.clear();
        self.factory.release(true)
    }
    pub fn release(&mut self, input: bool, media: bool) -> Result<()> {
        if input || media {
            for feed in &mut self.feeds {
                checked(feed.worker.release_input())?;
            }
            self.factory.release(media)?;
        }
        if media {
            self.feeds.clear();
        }
        Ok(())
    }
}
impl<F: WindowFactory> WorkerHandler<Rc<Routes>> for Video<F> {
    fn provision(&mut self, _w: &Rc<Routes>, approval: Provision) -> ProviderResult<()> {
        let (id, _, stamp, settings) = approval.into_parts();
        let fd = self.file.take().ok_or(ProviderError::Unavailable)?;
        let image = ApprovedExecutable::receive(fd, stamp).map_err(|_| {
            butterpollo_session::workstation::supervisor::RefusalReason::Application.into_error()
        })?;
        private(self.factory.approve(id, image, settings))
    }
    fn withdraw(&mut self, _w: &Rc<Routes>, id: u64) -> ProviderResult<()> {
        self.pending.withdraw(id);
        self.feeds
            .retain_mut(|f| !f.worker.withdraw_application(id));
        self.factory.withdraw(id);
        Ok(())
    }
    fn launch(
        &mut self,
        w: &Rc<Routes>,
        generation: u64,
        request: LaunchRequest,
    ) -> ProviderResult<LaunchReply> {
        if rpc::fenced() {
            return Err(ProviderError::Unavailable);
        }
        self.pending
            .dispatch(&mut self.factory, &w.identity, generation, request)
    }
    fn select(
        &mut self,
        w: &Rc<Routes>,
        generation: u64,
        scope: ApprovalScope,
        application: Application,
    ) -> ProviderResult<Selection> {
        if rpc::fenced() {
            return Err(ProviderError::Unavailable);
        }
        self.factory
            .select(&w.identity, generation, scope, application)
    }
    fn bind(&mut self, w: &Rc<Routes>, binding: Binding) -> ProviderResult<()> {
        if rpc::fenced() || self.feeds.len() >= 32 {
            return Err(ProviderError::Unavailable);
        }
        let socket = private(WorkstationMedia::take(
            self.file.take().ok_or(ProviderError::Unavailable)?,
        ))?;
        let ready = private(socket.as_fd().try_clone_to_owned().map_err(Into::into))?;
        let source = self.factory.claim(&w.identity, binding.selection())?;
        let live = Rc::downgrade(w);
        private(socket.write(&(), Instant::now() + Duration::from_secs(1)))?;
        let port = WatchedPort::new(socket, move || {
            !rpc::fenced() && live.upgrade().is_some_and(|w| w.check().is_ok())
        })?;
        self.feeds.push(Feed {
            ready,
            worker: Worker::new(port, binding, source)?,
        });
        Ok(())
    }
}
