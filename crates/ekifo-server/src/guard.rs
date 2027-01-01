//! Who may ask: pages this server sent, opened by someone who holds the token.

use std::fmt::Write;
use std::io;

use crate::http::{Refusal, Request};

const TOKEN_BYTES: usize = 32;
const SCHEME: &str = "Bearer ";

pub struct Token(String);

impl Token {
    pub fn random() -> io::Result<Self> {
        let mut bytes = [0; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let mut text = String::with_capacity(TOKEN_BYTES * 2);
        for byte in bytes {
            write!(text, "{byte:02x}").expect("writing to a string cannot fail");
        }
        Ok(Self(text))
    }

    /// Looks at every byte, so the time taken does not say how much of a guess was right.
    fn matches(&self, guess: &str) -> bool {
        let pairs = self.0.bytes().zip(guess.bytes());
        let difference = pairs.fold(0, |all, (a, b)| std::hint::black_box(all | (a ^ b)));
        self.0.len() == guess.len() && difference == 0
    }
}

pub struct Guard {
    host: String,
    origin: String,
    token: Token,
}

impl Guard {
    pub fn new(port: u16, token: Token) -> Self {
        let host = format!("127.0.0.1:{port}");
        Self {
            origin: format!("http://{host}"),
            host,
            token,
        }
    }

    pub fn url(&self) -> String {
        format!("{}/#token={}", self.origin, self.token.0)
    }

    /// Refuses other names for this address (DNS rebinding) and requests from other pages.
    ///
    /// Browsers leave `Origin` out of same-origin GETs, so only a GET may lack it.
    pub fn check_origin(&self, request: &Request) -> Result<(), Refusal> {
        if request.header("host")? != Some(self.host.as_str()) {
            return Err(Refusal::new(403, "host_refused", "the Host is not exact"));
        }
        let is_allowed = match request.header("origin")? {
            Some(origin) => origin == self.origin,
            None => request.method == "GET",
        };
        if !is_allowed {
            return Err(Refusal::new(
                403,
                "origin_refused",
                "the Origin is not exact",
            ));
        }
        Ok(())
    }

    /// Checks the token. Data also needs the browser, if it says so, to confirm a same-origin request.
    pub fn check_access(&self, request: &Request) -> Result<(), Refusal> {
        let site = request.header("sec-fetch-site")?;
        if site.is_some_and(|site| site != "same-origin") {
            return Err(Refusal::new(
                403,
                "origin_refused",
                "the request comes from another site",
            ));
        }
        let given = request.header("authorization")?;
        let token = given.and_then(|value| value.strip_prefix(SCHEME));
        if !token.is_some_and(|token| self.token.matches(token)) {
            return Err(Refusal::new(
                401,
                "token_refused",
                "open the address that ekifo serve printed",
            ));
        }
        Ok(())
    }
}
