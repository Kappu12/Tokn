use std::{
    fs,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokn::{
    collector::{Roots, Row, Snapshot},
    sync::{Link, Request, authorization, sync_once},
    usage::{Agent, Limit},
};
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn launch(dir: &Path, addr: &str) -> Server {
    let process = Command::new(env!("CARGO_BIN_EXE_tokn-server"))
        .env("TOKN_SERVER_DATA", dir)
        .env("TOKN_BIND", addr)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let guard = Server(process);
    for _ in 0..100 {
        if std::net::TcpStream::connect(addr).is_ok() {
            return guard;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("Relay did not start")
}
fn device(data: &Path) -> Roots {
    Roots {
        data: data.to_owned(),
        codex: data.join("codex"),
        claude: data.join("claude"),
    }
}
fn sample(n: u64) -> Snapshot {
    let mut s = Snapshot::default();
    s.days
        .entry(chrono::Local::now().date_naive())
        .or_default()
        .insert("test-model".into(), n);
    s.limits.push((
        Agent::Claude,
        vec![Limit {
            used: n as f64,
            observed: 1770000000,
            reset: None,
            minutes: Some(300),
        }],
    ));
    s.rows.push(Row {
        activity: vec![],
        agent: Agent::Claude,
        title: "private title".into(),
        model: "test-model".into(),
        total: n,
        last: 1770000000,
        active: true,
    });
    s
}
#[test]
fn two_devices_replace_totals_without_uploading_sessions() {
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string();
    let temp = std::env::temp_dir().join(format!(
        "tokn-relay-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let dir = temp.join("server");
    let a = device(&temp.join("a"));
    let b = device(&temp.join("b"));
    let server = launch(&dir, &addr);
    let link = Link {
        address: addr.clone(),
        secret: fs::read_to_string(dir.join("pairing.key")).unwrap(),
        minutes: 15,
    };
    let date = chrono::Local::now().date_naive();
    assert_eq!(sync_once(&a, &link, sample(12)).unwrap().day(date), 12);
    let both = sync_once(&b, &link, sample(17)).unwrap();
    assert_eq!(both.devices, 2);
    assert_eq!(both.day(date), 29);
    assert_eq!(both.rows.len(), 1);
    assert_eq!(both.limits.len(), 1);
    assert_eq!(both.limits[0].1[0].used, 17.);
    assert!(sync_once(&b, &link, both).is_err());
    // A malformed snapshot must never displace a valid one and leave all
    // other devices unable to read the relay.
    let malformed = Request {
        device: fs::read_to_string(b.data.join("device.id")).unwrap(),
        snapshot: Some("a".repeat(57)),
        known: Default::default(),
    };
    let response = ureq::post(format!("http://{addr}/v1/usage"))
        .header("Authorization", authorization(&link.secret))
        .send(serde_json::to_vec(&malformed).unwrap().as_slice());
    assert!(matches!(response, Err(ureq::Error::StatusCode(400))));
    assert_eq!(sync_once(&a, &link, sample(12)).unwrap().day(date), 29);
    let bad = Link {
        secret: "01".repeat(32),
        ..link.clone()
    };
    assert!(sync_once(&a, &bad, sample(999)).is_err());
    drop(server);
    let again = launch(&dir, &addr);
    assert_eq!(sync_once(&a, &link, sample(24)).unwrap().day(date), 41);
    assert_eq!(sync_once(&b, &link, sample(17)).unwrap().day(date), 41);
    let files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().unwrap() == "snapshot")
        .collect();
    assert_eq!(files.len(), 2);
    for file in files {
        let text = fs::read_to_string(file.path()).unwrap();
        assert!(!text.contains("private title") && !text.contains("test-model"));
    }
    drop(again);
    fs::remove_dir_all(temp).unwrap();
}
