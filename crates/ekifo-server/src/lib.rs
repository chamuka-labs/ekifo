#![forbid(unsafe_code)]
//! A read-only server for one world, for browsers on this machine only (ADR-005).

mod api;
mod assets;
mod guard;
mod http;

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ekifo_store::Store;

use guard::{Guard, Token};
use http::{Refusal, Request, Response};

/// Connections served at once. A browser opens about six to one host.
const MAX_CONNECTIONS: usize = 32;
/// Pause after a failed accept, such as when the process is out of file handles.
const ACCEPT_PAUSE: Duration = Duration::from_millis(50);
const API_PREFIX: &str = "/api/";

/// A bound server. Nothing is answered until [`Server::run`].
pub struct Server {
    listener: TcpListener,
    shared: Arc<Shared>,
}

struct Shared {
    guard: Guard,
    store: Mutex<Store>,
    connections: AtomicUsize,
}

impl Server {
    /// Binds an ephemeral port on 127.0.0.1. No other address can be chosen.
    ///
    /// Open the store with [`Store::open_read_only`], so that SQLite refuses writes as well.
    pub fn bind(store: Store) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let guard = Guard::new(listener.local_addr()?.port(), Token::random()?);
        Ok(Self {
            listener,
            shared: Arc::new(Shared {
                guard,
                store: Mutex::new(store),
                connections: AtomicUsize::new(0),
            }),
        })
    }

    pub fn address(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The address to open. It carries the access token in its fragment, which browsers do not send.
    pub fn url(&self) -> String {
        self.shared.guard.url()
    }

    pub fn run(self) -> ! {
        loop {
            let Ok((stream, _)) = self.listener.accept() else {
                thread::sleep(ACCEPT_PAUSE);
                continue;
            };
            let Some(slot) = Slot::take(&self.shared) else {
                // Dropping the stream closes it. Answering here could block the accept loop.
                continue;
            };
            // When no thread can start, the closure is dropped and the connection closes.
            let _ = thread::Builder::new().spawn(move || serve(&slot.0, stream));
        }
    }
}

/// One of the [`MAX_CONNECTIONS`] places, given back when dropped.
struct Slot(Arc<Shared>);

impl Slot {
    fn take(shared: &Arc<Shared>) -> Option<Self> {
        let slot = Self(Arc::clone(shared));
        let taken = shared.connections.fetch_add(1, Ordering::SeqCst);
        (taken < MAX_CONNECTIONS).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

fn serve(shared: &Shared, mut stream: TcpStream) {
    let answer = http::read_request(&mut stream).and_then(|request| respond(shared, &request));
    let response = answer.unwrap_or_else(|refusal| Response::refusal(&refusal));
    // The client may have gone away, which is its own business.
    let _ = response.send(&mut stream);
}

fn respond(shared: &Shared, request: &Request) -> Result<Response, Refusal> {
    shared.guard.check_origin(request)?;
    if request.method != "GET" {
        return Err(Refusal::new(
            405,
            "method_not_allowed",
            "only GET is served",
        ));
    }
    if let Some(endpoint) = request.path.strip_prefix(API_PREFIX) {
        shared.guard.check_access(request)?;
        return api::answer(&shared.store, endpoint, &request.query);
    }
    assets::find(&request.path).ok_or_else(Refusal::not_found)
}
