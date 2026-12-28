//! Single-household sync relay. One encrypted snapshot per device.
use std::{collections::BTreeMap, env, fs, io::Read, path::PathBuf};
use tiny_http::{Method, Response, Server};
use tokn::sync::{MAX, Reply, Request, Result, authorization, identity, private_write};

fn valid(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn valid_snapshot(data: &str) -> bool {
    (56..=MAX).contains(&data.len())
        && data.len().is_multiple_of(2)
        && data.bytes().all(|b| b.is_ascii_hexdigit())
}
fn main() -> Result<()> {
    let dir = env::var_os("TOKN_SERVER_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tokn-data"));
    let secret = identity(&dir.join("pairing.key"), 32)?;
    if env::args().any(|a| a == "--secret") {
        println!("{secret}");
        return Ok(());
    }
    let lan = env::args().any(|a| a == "--lan");
    let auth = authorization(&secret);
    let bind = env::var("TOKN_BIND").unwrap_or_else(|_| {
        if lan {
            "0.0.0.0:7319".into()
        } else {
            "127.0.0.1:7319".into()
        }
    });
    let server = Server::http(&bind)?;
    let mut store = BTreeMap::new();
    for file in fs::read_dir(&dir)?.flatten() {
        let path = file.path();
        if path.extension().is_some_and(|s| s == "snapshot")
            && let Some(id) = path.file_stem().and_then(|v| v.to_str())
            && valid(id)
        {
            if let Ok(data) = String::from_utf8(fs::read(&path)?)
                && valid_snapshot(&data)
            {
                store.insert(id.to_owned(), data);
            } else {
                eprintln!("Skipping a malformed snapshot");
            }
        }
    }
    println!("Tokn listening on {bind}");
    if bind.starts_with("127.") {
        println!("Local only. To pair over a trusted private network, restart with --lan.");
    } else {
        println!(
            "On each device open Settings and paste this server’s private IP and the pairing secret. Use HTTPS on untrusted networks."
        );
    }
    if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        println!("Pairing secret: {secret}")
    } else {
        println!("Read the pairing secret from pairing.key in the server data directory.")
    }
    for mut req in server.incoming_requests() {
        if req.url() == "/health" {
            let _ = req.respond(Response::from_string("ok"));
            continue;
        }
        if req.method() != &Method::Post || req.url() != "/v1/usage" {
            let _ = req.respond(Response::empty(404));
            continue;
        }
        if !req
            .headers()
            .iter()
            .any(|h| h.field.equiv("Authorization") && h.value.as_str() == auth)
        {
            let _ = req.respond(Response::empty(401));
            continue;
        }
        let mut bytes = Vec::new();
        if req
            .as_reader()
            .take(MAX as u64 + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX
        {
            let _ = req.respond(Response::empty(413));
            continue;
        }
        let Ok(input) = serde_json::from_slice::<Request>(&bytes) else {
            let _ = req.respond(Response::empty(400));
            continue;
        };
        if !valid(&input.device) {
            let _ = req.respond(Response::empty(400));
            continue;
        }
        if let Some(data) = input.snapshot {
            if !store.contains_key(&input.device) && store.len() >= 16 {
                let _ = req.respond(Response::empty(409));
                continue;
            }
            if !valid_snapshot(&data) {
                let _ = req.respond(Response::empty(400));
                continue;
            }
            if private_write(
                &dir.join(format!("{}.snapshot", input.device)),
                data.as_bytes(),
            )
            .is_err()
            {
                let _ = req.respond(Response::empty(500));
                continue;
            }
            store.insert(input.device.clone(), data);
        }
        if !store.contains_key(&input.device) {
            let _ = req.respond(Response::empty(409));
            continue;
        }
        let mut out = Reply::new();
        for (id, data) in &store {
            if id == &input.device {
                continue;
            }
            let same = input
                .known
                .get(id)
                .is_some_and(|v| v == blake3::hash(data.as_bytes()).to_hex().as_str());
            out.insert(id.clone(), if same { String::new() } else { data.clone() });
        }
        let _ = req.respond(Response::from_data(serde_json::to_vec(&out)?));
    }
    Ok(())
}
