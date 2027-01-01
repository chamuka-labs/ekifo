//! A running server and a client that sends exactly the bytes a test asks for.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use ekifo_core::{Draft, RecordId};
use ekifo_server::Server;
use ekifo_store::{Scope, Store, parse_events};
use serde_json::{Value, json};
use tempfile::TempDir;

const CLIENT_TIMEOUT: Duration = Duration::from_secs(20);
pub const MINI_LAB: &str = include_str!("../../../../fixtures/mini-lab/events.ndjson");
pub const NODE: &str = "01ba60d3-3800-7179-8324-169b915b3f38";
pub const ROOM: &str = "01ba60d3-3800-7cb5-891f-1dd0404877d1";
pub const TASK: &str = "01ba60d3-3800-7007-86fb-c4eb42a55e83";

pub struct Served {
    dir: TempDir,
    pub address: SocketAddr,
    pub token: String,
}

pub struct Reply {
    pub status: u16,
    pub head: String,
    pub body: String,
}

impl Served {
    pub fn demo() -> Self {
        Self::with(|_| {})
    }

    /// Serves the mini lab after `change` has added to it.
    pub fn with(change: impl FnOnce(&mut Store)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.db");
        let events = parse_events(MINI_LAB).unwrap();
        change(&mut Store::create_with(&path, "mini-lab", events).unwrap());
        Self::open(dir)
    }

    /// Serves a world restored from an export of the mini lab that holds only `scope`.
    pub fn scoped(scope: &Scope) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let events = parse_events(MINI_LAB).unwrap();
        let origin = dir.path().join("origin.db");
        let mut origin = Store::create_with(&origin, "mini-lab", events).unwrap();
        let bundle = origin.export_scoped(scope).unwrap();
        Store::import(&dir.path().join("world.db"), &bundle).unwrap();
        Self::open(dir)
    }

    fn open(dir: TempDir) -> Self {
        let path = dir.path().join("world.db");
        let server = Server::bind(Store::open_read_only(&path).unwrap()).unwrap();
        let address = server.address().unwrap();
        let token = server.url().split_once("#token=").unwrap().1.to_owned();
        thread::spawn(move || server.run());
        Self {
            dir,
            address,
            token,
        }
    }

    pub fn db(&self) -> PathBuf {
        self.dir.path().join("world.db")
    }

    pub fn host(&self) -> String {
        format!("127.0.0.1:{}", self.address.port())
    }

    pub fn send(&self, request: &[u8]) -> Reply {
        let mut stream = self.connect();
        stream.write_all(request).unwrap();
        receive(stream)
    }

    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
        stream
    }

    /// A request with the right Host and the given other header lines.
    pub fn request(&self, method: &str, target: &str, headers: &[String]) -> Reply {
        let mut lines = vec![
            format!("{method} {target} HTTP/1.1"),
            format!("Host: {}", self.host()),
        ];
        lines.extend_from_slice(headers);
        self.send((lines.join("\r\n") + "\r\n\r\n").as_bytes())
    }

    pub fn authorization(&self) -> String {
        format!("Authorization: Bearer {}", self.token)
    }

    pub fn ask(&self, target: &str) -> Reply {
        self.request("GET", target, &[self.authorization()])
    }

    pub fn json(&self, target: &str) -> Value {
        let reply = self.ask(target);
        assert_eq!(reply.status, 200, "{target}: {}", reply.body);
        reply.json()
    }
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    pub fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap().to_owned()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let mut lines = self.head.lines().filter_map(|line| line.split_once(": "));
        lines
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }
}

pub fn receive(mut stream: TcpStream) -> Reply {
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("a complete response");
    Reply {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

pub fn draft(event_type: &str, key: &str, structure: Value, content: Value) -> Draft {
    let record = RecordId {
        source_id: "src:registry".into(),
        record_key: key.into(),
        record_rev: 1,
        record_part: 0,
    };
    Draft::new(event_type, record, structure, content).unwrap()
}

pub fn space(n: usize, name: &str) -> Draft {
    draft(
        "entity.created",
        &format!("space/{n}"),
        json!({ "entity_id": format!("00000000-0000-7000-8000-{n:012}"), "kind": "physical.space" }),
        json!({ "name": name }),
    )
}
