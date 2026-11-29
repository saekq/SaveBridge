//! The local window server end to end, over real sockets: the session key and
//! host checks, the pages, and a conversion driven through the JSON API the
//! way the window drives it. Everything lives in a temporary folder; nothing
//! on this PC is read or written outside it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use savebridge_app::server::{run_gui, GuiOptions};
use savebridge_core::json::{self, Value};
use savebridge_core::util::{remove_test_dir, test_dir};

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        json::parse_bytes(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("a response head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).expect("a status code");
    Reply { status, head, body: raw[split + 4..].to_vec() }
}

struct Session {
    port: u16,
    token: String,
}

impl Session {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Reply {
        let text = body.map(|b| b.to_string_compact()).unwrap_or_default();
        http(self.port, method, path, &[("X-SaveBridge-Token", &self.token), ("Content-Type", "application/json")], text.as_bytes())
    }
    fn post(&self, path: &str, body: Value) -> Value {
        let r = self.call("POST", path, Some(&body));
        assert_eq!(r.status, 200, "{path}: {}", String::from_utf8_lossy(&r.body));
        r.json()
    }
    fn get(&self, path: &str) -> Value {
        let r = self.call("GET", path, None);
        assert_eq!(r.status, 200, "{path}: {}", String::from_utf8_lossy(&r.body));
        r.json()
    }
}

fn ps5_export(root: &Path) -> std::path::PathBuf {
    let d = root.join("PS5 export").join("PPSA01234").join("SAVEDATA00");
    std::fs::create_dir_all(d.join("sce_sys")).unwrap();
    let sfo = savebridge_core::ps::sfo::Sfo::synthesize_save("PPSA01234", "SAVEDATA00", "Main", "Chapter 2", "", 96, 0).build();
    std::fs::write(d.join("sce_sys/param.sfo"), sfo).unwrap();
    std::fs::write(d.join("save.dat"), (0..20_000u32).map(|i| (i * 7 % 251) as u8).collect::<Vec<u8>>()).unwrap();
    root.join("PS5 export")
}

#[test]
fn window_server_end_to_end() {
    let root = test_dir("app-server");
    // this process only: SaveBridge's data, and where it looks for saves
    std::env::set_var("SAVEBRIDGE_HOME", root.join("home"));
    std::env::set_var("LOCALAPPDATA", root.join("LocalAppData"));
    std::env::set_var("SAVEBRIDGE_QUIET", "1");
    for k in ["SCARLETT_DATA_DIR", "LEONIDA_DATA_DIR", "LEONIDA_SAVE_DIR", "XCL_DATA_ROOT", "SAVEBRIDGE_KEYS"] {
        std::env::remove_var(k);
    }
    let url_file = root.join("url.txt");
    std::env::set_var("SAVEBRIDGE_URL_FILE", &url_file);
    let export = ps5_export(&root.join("Downloads"));

    let server = std::thread::spawn(|| run_gui(GuiOptions { port: 0, open: false, exit_when_closed: false }));
    let t0 = Instant::now();
    let url = loop {
        if let Ok(u) = std::fs::read_to_string(&url_file) {
            if u.contains("#t=") {
                break u;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "the server did not start");
        std::thread::sleep(Duration::from_millis(20));
    };
    let port: u16 = url.split(':').nth(2).and_then(|p| p.split('/').next()).and_then(|p| p.parse().ok()).expect("port in the URL");
    let token = url.split("#t=").nth(1).unwrap().trim().to_string();
    let sb = Session { port, token: token.clone() };

    // the session key and the host checks
    assert_eq!(http(port, "GET", "/api/info", &[], b"").status, 403, "no key");
    assert_eq!(http(port, "GET", "/api/info", &[("X-SaveBridge-Token", "nope")], b"").status, 403, "wrong key");
    assert_eq!(http(port, "GET", "/api/info", &[("X-SaveBridge-Token", &token), ("Host", "attacker.example")], b"").status, 403, "DNS rebinding");
    assert_eq!(http(port, "GET", "/api/info", &[("X-SaveBridge-Token", &token), ("Origin", "https://attacker.example")], b"").status, 403, "cross-origin");
    assert_eq!(http(port, "GET", "/api/info", &[("X-SaveBridge-Token", &token), ("Host", &format!("localhost:{port}"))], b"").status, 200, "localhost");

    // the page and its files, with a content security policy
    let page = http(port, "GET", "/", &[], b"");
    assert_eq!(page.status, 200);
    let csp = page.header("Content-Security-Policy").expect("CSP on the page");
    assert!(csp.contains("script-src 'self'") && !csp.contains("unsafe-inline"), "{csp}");
    assert!(String::from_utf8_lossy(&page.body).contains("/app.js"));
    for f in ["/app.js", "/i18n.js", "/app.css", "/icon.svg"] {
        assert_eq!(http(port, "GET", f, &[], b"").status, 200, "{f}");
    }

    let info = sb.get("/api/info");
    assert_eq!(info.str_or("version", ""), savebridge_core::VERSION);
    assert!(info.get("formats").and_then(Value::as_arr).map(|a| a.len() >= 10).unwrap_or(false));
    assert!(info.get("errors").and_then(Value::as_arr).map(|a| !a.is_empty()).unwrap_or(false));

    // Add saves: only the chosen folder is looked at
    let found = sb.post("/api/scan", Value::obj().with("known", false).with("folders", vec![export.display().to_string()]));
    let items = found.as_arr().unwrap();
    assert_eq!(items.len(), 1, "{}", found.to_string_compact());
    assert_eq!(items[0].str_or("format", ""), "ps5-folder");
    let src = items[0].str_or("root", "").to_string();
    assert!(items[0].pointer("summary/slots").and_then(Value::as_u64) == Some(1));

    let insp = sb.post("/api/inspect", Value::obj().with("path", src.as_str()).with("format", "ps5-folder"));
    assert_eq!(insp.get("ok").and_then(Value::as_bool), Some(true));
    assert!(insp.pointer("report/score").and_then(Value::as_u64).unwrap_or(0) >= 70);

    let hex = sb.post("/api/hex", Value::obj().with("path", src.as_str()).with("format", "ps5-folder").with("slot", "SAVEDATA00").with("blob", "sce_sys/param.sfo").with("system", true));
    assert!(hex.get("highlights").and_then(Value::as_arr).map(|h| !h.is_empty()).unwrap_or(false), "param.sfo fields are pointed out");

    // naming the game behind a title ID SaveBridge has no profile for, and
    // a field map of its own file shown in the hex view
    let named = sb.post("/api/profiles/name", Value::obj().with("name", "Server Test Game").with("ps_title_id", "PPSA01234"));
    assert_eq!(named.pointer("profile/name").and_then(Value::as_str), Some("Server Test Game"), "{}", named.to_string_compact());
    let file = named.pointer("profile/path").and_then(Value::as_str).expect("written to a file").to_string();
    let mut prof = json::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    prof.set("fields", Value::Arr(vec![Value::obj().with("file", "save.dat").with("at", 4).with("type", "u32").with("name", "level")]));
    std::fs::write(&file, prof.to_string_pretty()).unwrap();
    let listed = sb.get("/api/profiles");
    assert!(listed.get("problems").and_then(Value::as_arr).map(Vec::is_empty).unwrap_or(false), "{}", listed.to_string_compact());
    let insp = sb.post("/api/inspect", Value::obj().with("path", src.as_str()).with("format", "ps5-folder"));
    assert_eq!(insp.pointer("profile/name").and_then(Value::as_str), Some("Server Test Game"));
    let hex = sb.post("/api/hex", Value::obj().with("path", src.as_str()).with("format", "ps5-folder").with("slot", "SAVEDATA00").with("blob", "save.dat"));
    let hl = hex.get("highlights").and_then(Value::as_arr).cloned().unwrap_or_default();
    assert!(hl.iter().any(|h| h.str_or("label", "").starts_with("level (u32)") && h.get("offset").and_then(Value::as_u64) == Some(4) && h.get("length").and_then(Value::as_u64) == Some(4)), "{hl:?}");

    // the wizard: preview, then convert into a ScarlettPort folder
    let saves = root.join("LocalAppData").join("ScarlettPort").join("data").join("7952987A").join("saves");
    let req = Value::obj()
        .with("source", src.as_str())
        .with("source_format", "ps5-folder")
        .with("target", Value::obj().with("format", "scarlett").with("path", saves.display().to_string()).with("options", Value::obj()))
        .with("backup", true)
        .with("verify", true);
    let preview = sb.post("/api/preview", req.clone());
    assert_eq!(preview.pointer("slots/0/to").and_then(Value::as_str), Some("SAVEDATA00"));
    assert!(preview.str_or("cli", "").starts_with("savebridge convert"));

    let wait = |job: &str| -> Value {
        let t0 = Instant::now();
        loop {
            let st = sb.get(&format!("/api/job?id={job}"));
            if st.str_or("state", "") != "running" {
                return st;
            }
            assert!(t0.elapsed() < Duration::from_secs(60), "job {job} did not finish");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let job = sb.post("/api/convert", req.clone());
    let st = wait(job.str_or("job", ""));
    assert_eq!(st.str_or("state", ""), "done", "{}", st.to_string_compact());
    assert_eq!(st.pointer("results/0/report/verified").and_then(Value::as_bool), Some(true));
    let (done, total) = (st.pointer("progress/done").and_then(Value::as_u64), st.pointer("progress/total").and_then(Value::as_u64));
    assert!(total.unwrap_or(0) > 0 && done == total, "bytes written are reported: {done:?} of {total:?}");
    let stages: Vec<String> = st.get("events").and_then(Value::as_arr).unwrap().iter().filter(|e| e.str_or("type", "") == "stage").map(|e| e.str_or("id", "").to_string()).collect();
    assert_eq!(stages.first().map(String::as_str), Some("detect"));
    assert_eq!(stages.last().map(String::as_str), Some("verify"));

    // again into the same place: refused without "replace", backed up with it
    let st = wait(sb.post("/api/convert", req.clone()).str_or("job", ""));
    assert_eq!(st.str_or("state", ""), "failed");
    assert_eq!(st.pointer("results/0/error/error").and_then(Value::as_str), Some("TARGET_EXISTS"));
    let st = wait(sb.post("/api/convert", req.clone().with("overwrite", true)).str_or("job", ""));
    assert_eq!(st.str_or("state", ""), "done", "{}", st.to_string_compact());
    let backup = st.pointer("results/0/report/backup_dir").and_then(Value::as_str).expect("a backup").to_string();
    let backups = sb.get("/api/backups");
    assert!(backups.as_arr().unwrap().iter().any(|b| b.str_or("path", "") == backup));

    // the new save shows up where the library looks
    let all = sb.post("/api/scan", Value::obj());
    assert!(all.as_arr().unwrap().iter().any(|i| i.str_or("format", "") == "scarlett"), "{}", all.to_string_compact());

    // SBIF export from the expert drawer
    let out = root.join("export.sbif");
    let st = wait(sb.post("/api/export-sbif", Value::obj().with("path", src.as_str()).with("format", "ps5-folder").with("output", out.display().to_string())).str_or("job", ""));
    assert_eq!(st.pointer("results/0/report/verified").and_then(Value::as_bool), Some(true));
    assert!(savebridge_core::sbif::is_sbif(&std::fs::read(&out).unwrap()));

    // a dropped folder: uploads may not climb out of their folder
    let up = sb.post("/api/upload/start", Value::obj().with("name", "drop"));
    let session = up.str_or("session", "").to_string();
    let bad = http(port, "PUT", &format!("/api/upload/file?session={session}&path=..%2F..%2Fescape.bin"), &[("X-SaveBridge-Token", &token)], b"x");
    assert_eq!(bad.status, 400);
    let good = http(port, "PUT", &format!("/api/upload/file?session={session}&path=PS5%20export%2FPPSA01234%2FSAVEDATA00%2Fsave.dat"), &[("X-SaveBridge-Token", &token)], &std::fs::read(export.join("PPSA01234/SAVEDATA00/save.dat")).unwrap());
    assert_eq!(good.status, 200);
    let sfo = std::fs::read(export.join("PPSA01234/SAVEDATA00/sce_sys/param.sfo")).unwrap();
    let good = http(port, "PUT", &format!("/api/upload/file?session={session}&path=PS5%20export%2FPPSA01234%2FSAVEDATA00%2Fsce_sys%2Fparam.sfo"), &[("X-SaveBridge-Token", &token)], &sfo);
    assert_eq!(good.status, 200);
    let fin = sb.post("/api/upload/finish", Value::obj().with("session", session.as_str()));
    assert!(fin.get("found").and_then(Value::as_arr).unwrap().iter().any(|f| f.str_or("format", "") == "ps5-folder"), "{}", fin.to_string_compact());

    // keys: what is loaded is reported by fingerprint, never by value
    let k = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let ks = sb.post("/api/keys", Value::obj().with("action", "set").with("fields", Value::obj().with("pfs_ekpfs", k)));
    assert!(!ks.to_string_compact().contains(k), "a key value came back from the API");
    assert_eq!(ks.pointer("keys/0/loaded").and_then(Value::as_bool), Some(true));
    let ks = sb.post("/api/keys", Value::obj().with("action", "clear"));
    assert_eq!(ks.pointer("keys/0/loaded").and_then(Value::as_bool), Some(false));

    assert_eq!(sb.call("POST", "/api/quit", Some(&Value::obj())).status, 200);
    let code = server.join().expect("server thread").expect("server result");
    assert_eq!(code, 0);
    remove_test_dir(&root);
}
