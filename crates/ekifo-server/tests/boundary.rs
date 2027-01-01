//! GEN-08 (assumed from ADR-005): the localhost trust boundary, tested over real connections.

mod common;

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use common::{Reply, Served, receive, space};

const MAX_CONNECTIONS: usize = 32;
const STATUS: &str = "/api/status";
const SECURITY_HEADERS: [&str; 7] = [
    "Content-Security-Policy",
    "X-Content-Type-Options",
    "X-Frame-Options",
    "Referrer-Policy",
    "Cross-Origin-Opener-Policy",
    "Cross-Origin-Resource-Policy",
    "Cache-Control",
];

fn refused(reply: &Reply, status: u16, code: &str) {
    assert_eq!((reply.status, reply.code().as_str()), (status, code));
    hardened(reply);
}

fn hardened(reply: &Reply) {
    for name in SECURITY_HEADERS {
        assert!(reply.header(name).is_some(), "{name} in {}", reply.head);
    }
    assert!(!reply.head.to_lowercase().contains("access-control-"));
    let policy = reply.header("Content-Security-Policy").unwrap();
    assert!(policy.contains("default-src 'none'") && !policy.contains("unsafe"));
}

#[test]
fn it_listens_on_the_loopback_address_only() {
    let (one, other) = (Served::demo(), Served::demo());
    assert_eq!(one.address.ip().to_string(), "127.0.0.1");
    assert_ne!(one.address.port(), other.address.port());
    assert_ne!(one.token, other.token);
    assert_eq!(one.token.len(), 64);
}

#[test]
fn the_host_must_be_exact() {
    let served = Served::demo();
    let port = served.address.port();
    let token = served.authorization();
    let with_hosts = |hosts: &str| {
        served.send(format!("GET {STATUS} HTTP/1.1\r\n{hosts}{token}\r\n\r\n").as_bytes())
    };
    let exact = format!("Host: 127.0.0.1:{port}\r\n");
    assert_eq!(with_hosts(&exact).status, 200);
    for wrong in [
        format!("localhost:{port}"),
        "127.0.0.1".into(),
        format!("127.0.0.1:{}", port ^ 1),
        format!("evil.example:{port}"),
        format!("127.0.0.1.evil.example:{port}"),
        format!("[::1]:{port}"),
        String::new(),
    ] {
        refused(
            &with_hosts(&format!("Host: {wrong}\r\n")),
            403,
            "host_refused",
        );
    }
    refused(&with_hosts(""), 403, "host_refused");
    refused(&with_hosts(&exact.repeat(2)), 400, "bad_request");
}

#[test]
fn the_page_itself_also_needs_the_exact_host() {
    let served = Served::demo();
    let reply = served.send(b"GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    refused(&reply, 403, "host_refused");
}

#[test]
fn the_origin_must_be_exact_when_there_is_one() {
    let served = Served::demo();
    let from = |origin: &str| {
        let headers = [served.authorization(), format!("Origin: {origin}")];
        served.request("GET", STATUS, &headers)
    };
    let host = served.host();
    assert_eq!(from(&format!("http://{host}")).status, 200);
    for wrong in [
        "null".to_owned(),
        format!("https://{host}"),
        format!("http://localhost:{}", served.address.port()),
        "http://127.0.0.1".into(),
        "http://evil.example".into(),
        format!("http://{host}/"),
    ] {
        refused(&from(&wrong), 403, "origin_refused");
    }
    // A browser always sends the Origin of a request that is not a plain GET.
    let post = served.request("POST", STATUS, &[served.authorization()]);
    refused(&post, 403, "origin_refused");
}

#[test]
fn another_site_cannot_ask_even_with_the_token() {
    let served = Served::demo();
    let from = |site: &str| {
        let headers = [served.authorization(), format!("Sec-Fetch-Site: {site}")];
        served.request("GET", STATUS, &headers)
    };
    assert_eq!(from("same-origin").status, 200);
    for site in ["cross-site", "same-site", "none"] {
        refused(&from(site), 403, "origin_refused");
    }
}

#[test]
fn every_question_needs_the_token() {
    let served = Served::demo();
    let token = &served.token;
    let guesses = [
        String::new(),
        "Authorization: Bearer".into(),
        format!("Authorization: Bearer {}", "0".repeat(token.len())),
        format!("Authorization: Bearer {}", &token[1..]),
        format!("Authorization: Bearer {token}0"),
        format!("Authorization: Basic {token}"),
        format!("X-Token: {token}"),
        format!("Cookie: token={token}"),
    ];
    for path in [
        "status", "radar", "world", "graph", "entity", "diff", "nothing",
    ] {
        for guess in &guesses {
            let headers: Vec<_> = Some(guess.clone())
                .filter(|g| !g.is_empty())
                .into_iter()
                .collect();
            let reply = served.request("GET", &format!("/api/{path}"), &headers);
            refused(&reply, 401, "token_refused");
            assert_eq!(reply.header("WWW-Authenticate"), Some("Bearer"));
        }
    }
    let in_query = served.request("GET", &format!("{STATUS}?token={token}"), &[]);
    refused(&in_query, 401, "token_refused");
    // Even beside a valid header, so that no client gets used to sending it in the request line.
    refused(
        &served.ask(&format!("{STATUS}?token={token}")),
        400,
        "bad_request",
    );
}

#[test]
fn nothing_can_be_written_or_preflighted() {
    let served = Served::demo();
    let headers = [
        served.authorization(),
        format!("Origin: http://{}", served.host()),
    ];
    for method in ["POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"] {
        let reply = served.request(method, STATUS, &headers);
        if method == "HEAD" {
            assert_eq!(reply.status, 405);
            continue;
        }
        refused(&reply, 405, "method_not_allowed");
        assert_eq!(reply.header("Allow"), Some("GET"));
    }
    let preflight = [
        "Origin: http://evil.example".to_owned(),
        "Access-Control-Request-Method: GET".into(),
    ];
    refused(
        &served.request("OPTIONS", STATUS, &preflight),
        403,
        "origin_refused",
    );
}

#[test]
fn the_page_holds_no_world_data_and_needs_no_token() {
    let served = Served::demo();
    let page = served.request("GET", "/", &[]);
    assert_eq!(page.status, 200);
    hardened(&page);
    assert!(!page.body.contains("mini-lab") && !page.body.contains(&served.token));
    for inline in ["<style", "style=", "onclick", "http://", "https://"] {
        assert!(!page.body.contains(inline), "{inline}");
    }
    for path in [
        "/nothing",
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/js/",
        "/js",
    ] {
        refused(&served.request("GET", path, &[]), 404, "not_found");
    }
}

#[test]
fn malformed_and_oversized_requests_are_refused() {
    let served = Served::demo();
    let host = served.host();
    let garbage = served.send(b"\x16\x03\x01\x02\x00\x01\r\n\r\n");
    refused(&garbage, 400, "bad_request");
    let absolute = format!("GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\n\r\n");
    refused(&served.send(absolute.as_bytes()), 400, "bad_request");
    for broken in ["?entity=%zz", "?entity=a&entity=b", "?surprise=1"] {
        let reply = served.ask(&format!("/api/entity{broken}"));
        refused(&reply, 400, "bad_request");
    }
    let big = format!("X-Filler: {}", "a".repeat(64 * 1024));
    refused(&served.request("GET", "/", &[big]), 431, "head_too_large");
    let many: Vec<_> = (0..100).map(|n| format!("X-Filler-{n}: a")).collect();
    refused(&served.request("GET", "/", &many), 431, "head_too_large");
    for body in ["Content-Length: 5", "Transfer-Encoding: chunked"] {
        let reply = served.request("GET", "/", &[body.into()]);
        refused(&reply, 413, "body_refused");
    }
}

#[test]
fn a_slow_client_is_cut_off_and_does_not_block_others() {
    let served = Served::demo();
    let started = Instant::now();
    let mut slow = served.connect();
    slow.write_all(b"GET / HTTP/1.1\r\n").unwrap();
    assert_eq!(served.ask(STATUS).status, 200);
    let reply = receive(slow);
    refused(&reply, 408, "timeout");
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn idle_connections_cannot_pile_up() {
    let served = Served::demo();
    let idle: Vec<_> = (0..MAX_CONNECTIONS).map(|_| served.connect()).collect();
    let started = Instant::now();
    let mut nothing = [0; 1];
    let turned_away = served.connect().read(&mut nothing);
    assert!(turned_away.is_ok_and(|read| read == 0));
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(idle);
    let deadline = Instant::now() + Duration::from_secs(10);
    let is_back = || {
        let mut stream = served.connect();
        let request = format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", served.host());
        let mut first = [0; 1];
        stream.write_all(request.as_bytes()).is_ok()
            && stream.read(&mut first).is_ok_and(|read| read == 1)
    };
    while !is_back() {
        assert!(Instant::now() < deadline, "the server did not recover");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn an_answer_is_never_larger_than_the_limit() {
    const LIMIT: usize = 1024 * 1024;
    let served = Served::with(|store| {
        let long = "n".repeat(4096);
        let spaces: Vec<_> = (0..300).map(|n| space(n, &long)).collect();
        store.append(&spaces, 0).unwrap();
    });
    let first = served.ask("/api/world");
    assert!(first.status == 200 && first.body.len() < LIMIT);
    let page = first.json()["page"].clone();
    assert_eq!(
        (&page["truncated"], &page["total"]),
        (&true.into(), &314.into())
    );

    // Following the pages reaches everything once.
    let mut seen = std::collections::BTreeSet::new();
    while seen.len() < 314 {
        let page = served.json(&format!("/api/world?offset={}", seen.len()))["page"].clone();
        let items = page["items"].as_array().unwrap();
        assert!(!items.is_empty());
        for item in items {
            assert!(seen.insert(item["entity_id"].as_str().unwrap().to_owned()));
        }
    }

    let huge = Served::with(|store| {
        store.append(&[space(0, &"n".repeat(LIMIT))], 0).unwrap();
    });
    refused(&huge.ask("/api/world"), 422, "answer_too_large");
}
