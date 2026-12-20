//! The GUI thread owns the request ledger. Producers send values and never borrow an editor.
use super::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub type Wake = Arc<dyn Fn() + Send + Sync>;
const TTL: Duration = Duration::from_secs(600);
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
const ENTRY_LIMIT: usize = 256;
const MAX_PENDING: usize = 24;
struct Record {
    digest: blake3::Hash,
    cancel: Arc<AtomicBool>,
    reply: Reply,
    touched: Instant,
    bytes: usize,
}
#[derive(Clone)]
pub struct Task {
    pub id: String,
    cancel: Arc<AtomicBool>,
    results: mpsc::Sender<Reply>,
    wake: Wake,
}
impl Task {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            return Err(reject("cancelled", "Операция отменена"));
        }
        Ok(())
    }
    pub fn finish(&self, r: Reply) {
        let _ = self.results.send(r.with_id(&self.id));
        (self.wake)();
    }
    pub fn stage(&self, name: &str) {
        self.finish(Reply::pending(Status::Running, &self.id, name))
    }
    pub fn run(self, work: impl FnOnce(&Task) -> Result<Reply> + Send + 'static) -> Result<Reply> {
        let reply = Reply::pending(Status::Accepted, &self.id, "queued");
        std::thread::Builder::new()
            .name("editor-command".into())
            .spawn(move || {
                let result = if self.cancelled() {
                    cancelled()
                } else {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&self)))
                        .map(|r| r.unwrap_or_else(failure))
                        .unwrap_or_else(|_| Reply::failed("internal", "Фоновая операция прервана"))
                };
                self.finish(if self.cancelled() && result.status == Status::Failed {
                    cancelled()
                } else {
                    result
                })
            })?;
        Ok(reply)
    }
}

pub fn cancelled() -> Reply {
    Reply {
        status: Status::Cancelled,
        ..Reply::failed("cancelled", "Запрос отменён до применения")
    }
}
pub struct Jobs {
    records: HashMap<String, Record>,
    expired: VecDeque<String>,
    results: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
    wake: Wake,
}

impl Jobs {
    pub fn new(wake: Wake) -> Self {
        let (results, rx) = mpsc::channel();
        Self {
            records: HashMap::new(),
            expired: VecDeque::new(),
            results,
            rx,
            wake,
        }
    }
    fn prune(&mut self) {
        let mut bytes = self.records.values().map(|r| r.bytes).sum::<usize>();
        while let Some((key, r)) = self
            .records
            .iter()
            .filter(|(_, r)| !r.reply.status.pending())
            .min_by_key(|(_, r)| r.touched)
        {
            if r.touched.elapsed() < TTL
                && self.records.len() <= ENTRY_LIMIT
                && bytes <= MEMORY_LIMIT
            {
                break;
            }
            bytes -= r.bytes;
            let key = key.clone();
            self.records.remove(&key);
            self.expired.push_back(key);
            if self.expired.len() > 4096 {
                self.expired.pop_front();
            }
        }
    }
    pub fn drain(&mut self) {
        while let Ok(reply) = self.rx.try_recv() {
            let id = reply.request_id.clone().unwrap();
            self.update(&id, reply);
        }
    }
    pub fn begin(&mut self, id: &str, cmd: &Command) -> Result<Option<Reply>> {
        self.prune();
        ensure!(api::valid_id(id), "Недопустимый request_id");
        let digest = blake3::hash(&serde_json::to_vec(cmd)?);
        if let Some(r) = self.records.get(id) {
            if r.digest != digest {
                return Err(reject(
                    "request_conflict",
                    "Другие аргументы с тем же request_id",
                ));
            }
            return Ok(Some(r.reply.clone()));
        }
        if self.expired.iter().any(|key| key == id) {
            return Err(reject(
                "unknown_request",
                "Результат устарел. Сверьте состояние перед повтором",
            ));
        }
        if self
            .records
            .values()
            .filter(|r| r.reply.status.pending())
            .count()
            >= MAX_PENDING
        {
            return Err(reject("busy", "Заполнена очередь редактора"));
        }
        self.records.insert(
            id.to_owned(),
            Record {
                digest,
                cancel: Arc::new(AtomicBool::new(false)),
                reply: Reply::pending(Status::Accepted, id, "queued"),
                touched: Instant::now(),
                bytes: 0,
            },
        );
        Ok(None)
    }
    pub fn task(&self, id: &str) -> Task {
        Task {
            id: id.to_owned(),
            cancel: self.records[id].cancel.clone(),
            results: self.results.clone(),
            wake: self.wake.clone(),
        }
    }
    pub fn update(&mut self, id: &str, mut result: Reply) {
        if let Some(r) = self.records.get_mut(id)
            && r.reply.status.pending()
        {
            result.request_id = Some(id.into());
            r.bytes = result.png.as_ref().map_or(0, |s| s.len())
                + serde_json::to_vec(&(&result.data, &result.effects)).map_or(0, |v| v.len());
            r.touched = Instant::now();
            r.reply = result;
            self.prune();
        }
    }
    pub fn query(&mut self, id: &str, cancel: bool) -> Reply {
        self.drain();
        self.prune();
        let Some(r) = self.records.get(id) else {
            return Reply::failed(
                "unknown_request",
                "Нет результата в этом сеансе. Проверьте состояние перед новой попыткой",
            )
            .with_id(id);
        };
        if cancel && r.reply.status.pending() {
            r.cancel.store(true, Ordering::Release);
            (self.wake)();
            return Reply::pending(Status::Running, id, "cancelling");
        }
        r.reply.clone()
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        for r in self.records.values() {
            r.cancel.store(true, Ordering::Release)
        }
    }
}
