// SPDX-License-Identifier: AGPL-3.0-or-later
//! HTTP for the engine: `kernoid-http`'s client that waits, with what every request here has in common – up to ten
//! redirects (never from HTTPS to HTTP; a token never goes to another host), the proxies of the environment and the
//! certificates the system trusts. A status is no error; who asks looks at it.
//!
//! For threads of their own, as every caller has: the client must not run on a thread of an async runtime.

use std::time::Duration;

use kernoid_http::blocking::{Client, RequestBuilder};

/// Redirects followed before giving up
const REDIRECTS: usize = 10;
/// The largest answer read where nothing else is said
pub const ANSWER: usize = 10 * 1024 * 1024;

/// A client that gives a whole exchange `timeout`
pub fn client(user_agent: &str, timeout: Duration) -> Result<Client, String> {
    waiting(kernoid_http::Client::builder().user_agent(user_agent).timeout(timeout))
}

/// A client for large files: no limit for the whole, `connect` for a connection and `silence` without a byte
pub fn downloads(user_agent: &str, connect: Duration, silence: Duration) -> Result<Client, String> {
    waiting(kernoid_http::Client::builder().user_agent(user_agent).connect_timeout(connect).read_timeout(silence))
}

fn waiting(builder: kernoid_http::ClientBuilder) -> Result<Client, String> {
    let client = builder.redirects(REDIRECTS).build().map_err(|e| e.to_string())?;
    Client::new(client).map_err(|e| omaflake_core::error::os_text(&e))
}

/// Sends the request: (status, body of at most `limit` bytes)
pub fn answer(request: RequestBuilder, limit: usize) -> Result<(u16, Vec<u8>), String> {
    let response = request.send().map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.bytes(limit).map_err(|e| e.to_string())?;
    Ok((status, body.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Answers one request per answer, then holds the connection as long as `open`; the heads it saw, in lower case
    fn server(answers: Vec<String>, open: Duration) -> (String, mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for answer in answers {
                let Ok((mut c, _)) = l.accept() else { return };
                let lines = BufReader::new(c.try_clone().unwrap()).lines();
                let head: Vec<String> = lines.map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
                let _ = tx.send(head.join("\n").to_lowercase());
                let _ = c.write_all(answer.as_bytes());
                std::thread::sleep(open);
            }
        });
        (url, rx)
    }

    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn moved(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    const SOON: Duration = Duration::from_secs(20);

    #[test]
    fn a_redirect_is_followed_and_the_token_stays() {
        let (other, there) = server(vec![ok("file")], Duration::ZERO);
        let (url, here) = server(vec![moved("/again"), moved(&format!("{other}/file"))], Duration::ZERO);
        let request = client("omaflake", SOON).unwrap().get(&url).bearer_auth("secret").header("Range", "bytes=1-");
        assert_eq!(answer(request, ANSWER).unwrap(), (200, b"file".to_vec()));
        assert!(here.recv().unwrap().contains("authorization: bearer secret"));
        let again = here.recv().unwrap();
        assert!(again.starts_with("get /again ") && again.contains("authorization: bearer secret"), "{again}");
        let elsewhere = there.recv().unwrap();
        assert!(!elsewhere.contains("secret") && elsewhere.contains("range: bytes=1-"), "{elsewhere}");
        assert!(elsewhere.contains("user-agent: omaflake"), "{elsewhere}");
    }

    #[test]
    fn a_status_is_an_answer_and_a_long_body_an_error() {
        let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno".to_string();
        let (url, _seen) = server(vec![missing, ok("12345")], Duration::ZERO);
        let client = client("omaflake", SOON).unwrap();
        assert_eq!(answer(client.get(&url), ANSWER).unwrap(), (404, b"no".to_vec()));
        assert!(answer(client.get(&url), 4).is_err());
    }

    #[test]
    fn a_server_that_falls_silent_is_given_up() {
        let half = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhalf".to_string();
        let (url, _seen) = server(vec![half], SOON);
        let client = downloads("omaflake", SOON, Duration::from_millis(300)).unwrap();
        let mut response = client.get(&url).send().unwrap();
        assert_eq!(response.chunk().unwrap().as_deref(), Some(b"half".as_slice()));
        assert!(response.chunk().unwrap_err().is_timeout());
    }
}
