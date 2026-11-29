//! The local app server: the UI's assets and its JSON API, on 127.0.0.1 only.
//!
//! Every API call must carry the session token (`X-SaveBridge-Token`), which
//! only the window SaveBridge opened knows (it travels in the URL fragment,
//! which browsers never send to a server), and a `Host` of this loopback
//! address, so neither another web page nor DNS rebinding can reach it.

pub mod api;
pub mod http;
pub mod jobs;

use std::collections::HashMap;
use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use savebridge_core::error::Result;
use savebridge_core::keys::KeyBundle;
use savebridge_core::model::SaveSet;

use crate::settings::Settings;
use http::{Request, Response};

pub struct GuiOptions {
    pub port: u16,
    pub open: bool,
    /// Quit when the window has been gone for a while (the windowless exe).
    pub exit_when_closed: bool,
}

pub struct State {
    pub token: String,
    pub port: u16,
    pub keys: Mutex<KeyBundle>,
    pub settings: Mutex<Settings>,
    pub jobs: jobs::Jobs,
    pub uploads: Mutex<HashMap<String, PathBuf>>,
    pub cache: Mutex<HashMap<String, (Instant, Arc<SaveSet>)>>,
    pub heartbeat: Mutex<Option<Instant>>,
    pub started: Instant,
    pub quit: AtomicBool,
    /// Connections being served now (capped at `MAX_CONNECTIONS`).
    pub connections: std::sync::atomic::AtomicUsize,
    pub gui_mode: bool,
}

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn log(msg: &str) {
    let line = format!("{} {msg}\n", savebridge_core::util::rfc3339(savebridge_core::util::now_unix()));
    if std::env::var_os("SAVEBRIDGE_QUIET").is_none() {
        print!("{line}");
    }
    let dir = savebridge_core::util::savebridge_home().join("logs");
    if std::fs::create_dir_all(&dir).is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("savebridge.log")) {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// Keys remembered on this PC (DPAPI), plus a keys.json named by SAVEBRIDGE_KEYS.
fn startup_keys() -> savebridge_core::keys::KeyBundle {
    let mut k = api::remembered_keys().unwrap_or_default();
    if let Some(p) = crate::cli::env_keys_path() {
        match savebridge_core::keys::KeyBundle::load(std::path::Path::new(&p)) {
            Ok(env) => {
                k.merge(&env);
                if k.source.is_none() {
                    k.source = env.source;
                }
            }
            Err(e) => log(&format!("SAVEBRIDGE_KEYS: {e}")),
        }
    }
    k
}

pub fn run_gui(opts: GuiOptions) -> Result<i32> {
    savebridge_core::formats::set_process_role("window");
    let listener = TcpListener::bind(("127.0.0.1", opts.port)).map_err(|e| savebridge_core::error::sb(savebridge_core::Code::IO_ERROR, format!("cannot listen on 127.0.0.1:{}: {e}", opts.port)))?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(State {
        token: savebridge_core::util::random_token(),
        port,
        keys: Mutex::new(startup_keys()),
        settings: Mutex::new(Settings::load()),
        jobs: Mutex::new(HashMap::new()),
        uploads: Mutex::new(HashMap::new()),
        cache: Mutex::new(HashMap::new()),
        heartbeat: Mutex::new(None),
        started: Instant::now(),
        quit: AtomicBool::new(false),
        connections: std::sync::atomic::AtomicUsize::new(0),
        gui_mode: opts.exit_when_closed,
    });
    let url = format!("http://127.0.0.1:{port}/#t={}", state.token);
    log(&format!("SaveBridge {} at http://127.0.0.1:{port}/", savebridge_core::VERSION));
    if opts.open {
        let how = crate::launch::open_app_window(&url);
        log(&format!("opened in {how}"));
    }
    if !opts.open || !opts.exit_when_closed {
        println!("Open this address to use SaveBridge (it includes this session's key):\n  {url}\nPress Ctrl+C to stop.");
    }
    if let Ok(p) = std::env::var("SAVEBRIDGE_URL_FILE") {
        let _ = std::fs::write(p, &url);
    }
    listener.set_nonblocking(true)?;
    loop {
        if state.quit.load(Ordering::SeqCst) {
            break;
        }
        if opts.exit_when_closed && !jobs::running(&state.jobs) {
            let last = *lock(&state.heartbeat);
            let idle = match last {
                Some(t) => t.elapsed() > Duration::from_secs(20),
                None => state.started.elapsed() > Duration::from_secs(120),
            };
            if idle {
                log("window closed; quitting");
                break;
            }
        }
        match listener.accept() {
            Ok((stream, _)) => {
                // A client that opens connections and sends nothing cannot
                // pile up threads: past the cap, new connections are closed.
                if state.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    state.connections.fetch_sub(1, Ordering::SeqCst);
                    drop(stream);
                    continue;
                }
                let st = state.clone();
                std::thread::spawn(move || {
                    // The slot is given back however the request ends, even
                    // by a panic: otherwise 64 crashed requests would leave
                    // the window unable to reach its own server.
                    let _slot = ConnectionSlot(st.clone());
                    handle_connection(st, stream);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                log(&format!("accept failed: {e}"));
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
    Ok(0)
}

const MAX_CONNECTIONS: usize = 64;

struct ConnectionSlot(Arc<State>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle_connection(state: Arc<State>, stream: TcpStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut reader = BufReader::with_capacity(64 * 1024, stream);
    let req = match http::read_head(&mut reader) {
        Ok(Some(r)) => r,
        _ => return,
    };
    // The head had a short deadline; a body (an upload) gets the usual one.
    let _ = reader.get_ref().set_read_timeout(Some(Duration::from_secs(60)));
    // A bug in one handler answers this request with an error; it does
    // not take the thread, the connection slot or the window with it.
    let resp = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(&state, &req, &mut reader))).unwrap_or_else(|_| {
        log(&format!("internal error while answering {} {}", req.method, req.path));
        api::internal_error()
    });
    let _ = http::write_response(&mut out, &resp);
}

fn host_ok(state: &State, req: &Request) -> bool {
    let host = req.header("host").unwrap_or("");
    host == format!("127.0.0.1:{}", state.port) || host == format!("localhost:{}", state.port)
}

fn origin_ok(state: &State, req: &Request) -> bool {
    match req.header("origin") {
        None => true,
        Some(o) => o == format!("http://127.0.0.1:{}", state.port) || o == format!("http://localhost:{}", state.port),
    }
}

fn token_ok(state: &State, req: &Request) -> bool {
    let given = req.header("x-savebridge-token").or_else(|| req.q("t")).unwrap_or("");
    savebridge_core::crypto::ct_eq(given.as_bytes(), state.token.as_bytes())
}

fn route(state: &Arc<State>, req: &Request, body: &mut BufReader<TcpStream>) -> Response {
    if !host_ok(state, req) {
        return Response::text(403, "forbidden host");
    }
    if req.method == "GET" && !req.path.starts_with("/api/") {
        return crate::ui::asset(&req.path);
    }
    if !req.path.starts_with("/api/") {
        return Response::text(404, "not found");
    }
    if !origin_ok(state, req) || !token_ok(state, req) {
        return Response::text(403, "forbidden");
    }
    api::dispatch(state, req, body)
}
