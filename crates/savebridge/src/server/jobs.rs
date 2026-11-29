//! Background jobs (conversions, exports) with the events the UI shows.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use savebridge_core::convert::{self, Event, Request};
use savebridge_core::json::Value;

pub struct Job {
    pub id: String,
    pub kind: String,
    pub state: &'static str,
    pub events: Vec<Value>,
    pub results: Vec<Value>,
    pub error: Option<Value>,
    pub started: Instant,
    pub total: usize,
    pub current: usize,
    /// Bytes written and to write in the current item's write stage.
    pub progress: (u64, u64),
}

impl Job {
    pub fn to_json(&self, since: usize) -> Value {
        Value::obj()
            .with("id", self.id.as_str())
            .with("kind", self.kind.as_str())
            .with("state", self.state)
            .with("events", Value::Arr(self.events.iter().skip(since).cloned().collect()))
            .with("event_count", self.events.len())
            .with("results", Value::Arr(self.results.clone()))
            .with("error", self.error.clone())
            .with("elapsed_ms", self.started.elapsed().as_millis() as u64)
            .with("total", self.total)
            .with("current", self.current)
            .with("progress", Value::obj().with("done", self.progress.0).with("total", self.progress.1))
    }
}

pub type Jobs = Mutex<HashMap<String, Arc<Mutex<Job>>>>;

fn event_json(e: &Event, item: usize) -> Value {
    match e {
        Event::Stage { id, label } => Value::obj().with("type", "stage").with("id", *id).with("label", label.as_str()).with("item", item),
        Event::Detail(d) => Value::obj().with("type", "detail").with("text", d.as_str()).with("item", item),
        Event::Note(n) => Value::obj().with("type", "note").with("note", n.to_json()).with("item", item),
    }
}

pub fn running(jobs: &Jobs) -> bool {
    jobs.lock().unwrap_or_else(|e| e.into_inner()).values().any(|j| j.lock().unwrap_or_else(|e| e.into_inner()).state == "running")
}

/// Runs the requests one after the other (a batch is a list of one or more).
pub fn spawn_convert(jobs: &Jobs, requests: Vec<Request>) -> String {
    let id = savebridge_core::util::hex(&savebridge_core::util::random_bytes(8));
    let job = Arc::new(Mutex::new(Job {
        id: id.clone(),
        kind: "convert".into(),
        state: "running",
        events: Vec::new(),
        results: Vec::new(),
        error: None,
        started: Instant::now(),
        total: requests.len(),
        current: 0,
        progress: (0, 0),
    }));
    jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), job.clone());
    std::thread::spawn(move || {
        let mut failed = 0;
        let jp = job.clone();
        savebridge_core::progress::set_sink(Some(Box::new(move |done, total| {
            jp.lock().unwrap_or_else(|e| e.into_inner()).progress = (done, total);
        })));
        for (i, req) in requests.iter().enumerate() {
            job.lock().unwrap_or_else(|e| e.into_inner()).current = i;
            let j2 = job.clone();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                convert::convert(req, &mut |e| j2.lock().unwrap_or_else(|e| e.into_inner()).events.push(event_json(&e, i)))
            }));
            let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(Ok(report)) => j.results.push(Value::obj().with("item", i).with("ok", true).with("report", report.to_json())),
                Ok(Err(e)) => {
                    failed += 1;
                    j.results.push(Value::obj().with("item", i).with("ok", false).with("error", e.to_json()).with("cli", req.cli()));
                }
                Err(_) => {
                    failed += 1;
                    j.results.push(Value::obj().with("item", i).with("ok", false).with("error", savebridge_core::SbError::code(savebridge_core::Code::INTERNAL).to_json()));
                }
            }
        }
        savebridge_core::progress::set_sink(None);
        let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
        j.current = j.total;
        j.state = if failed == 0 { "done" } else if failed == j.total { "failed" } else { "partial" };
        if failed > 0 && j.total == 1 {
            j.error = j.results.first().and_then(|r| r.get("error").cloned());
        }
    });
    id
}

/// An SBIF export as a job.
pub fn spawn_export(jobs: &Jobs, source: std::path::PathBuf, format: Option<String>, output: std::path::PathBuf, keys: savebridge_core::keys::KeyBundle) -> String {
    let id = savebridge_core::util::hex(&savebridge_core::util::random_bytes(8));
    let job = Arc::new(Mutex::new(Job { id: id.clone(), kind: "export".into(), state: "running", events: Vec::new(), results: Vec::new(), error: None, started: Instant::now(), total: 1, current: 0, progress: (0, 0) }));
    jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), job.clone());
    std::thread::spawn(move || {
        let push = |v: Value| job.lock().unwrap_or_else(|e| e.into_inner()).events.push(v);
        push(Value::obj().with("type", "stage").with("id", "read").with("label", "Reading the save").with("item", 0));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> savebridge_core::Result<Value> {
            let set = convert::read(&source, format.as_deref(), &keys)?;
            push(Value::obj().with("type", "stage").with("id", "write").with("label", "Writing SBIF").with("item", 0));
            savebridge_core::sbif::write_file(&set, &output)?;
            push(Value::obj().with("type", "stage").with("id", "verify").with("label", "Reading it back").with("item", 0));
            let back = savebridge_core::sbif::read_file(&output, true)?;
            Ok(Value::obj()
                .with("output", output.display().to_string())
                .with("verified", back.semantic_hash() == set.semantic_hash())
                .with("semantic_hash", savebridge_core::util::hex(&set.semantic_hash())))
        }))
        .unwrap_or_else(|_| Err(savebridge_core::SbError::code(savebridge_core::Code::INTERNAL)));
        let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
        j.current = 1;
        match r {
            Ok(v) => {
                j.results.push(Value::obj().with("item", 0).with("ok", true).with("report", v));
                j.state = "done";
            }
            Err(e) => {
                j.error = Some(e.to_json());
                j.results.push(Value::obj().with("item", 0).with("ok", false).with("error", e.to_json()));
                j.state = "failed";
            }
        }
    });
    id
}
