//! Reading from the sites that hold the videos.

use crate::util::{fail, Failure, Result};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::{Agent, AgentBuilder, Response};
use url::Url;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:142.0) Gecko/20100101 Firefox/142.0";
const MAX_PLAYLIST: u64 = 8 * 1024 * 1024;
const MAX_PIECE: u64 = 256 * 1024 * 1024;

pub type Headers = Vec<(String, String)>;

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    // The times are for each wait, not for the whole download.
    AGENT.get_or_init(|| {
        AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(20)).user_agent(USER_AGENT).build()
    })
}

/// The answer of a site, which may be a refusal.
pub fn fetch(url: &str, headers: &Headers, range: Option<&str>) -> Result<Response> {
    if !Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
        return fail("not a web address");
    }
    let mut request = agent().get(url);
    for (name, value) in headers {
        request = request.set(name, value);
    }
    if let Some(range) = range {
        request = request.set("Range", range);
    }
    match request.call() {
        Ok(response) | Err(ureq::Error::Status(_, response)) => Ok(response),
        Err(error) => Err(Failure(error.to_string())),
    }
}

pub fn is_readable(url: &str, headers: &Headers) -> bool {
    fetch(url, headers, None).is_ok_and(|response| response.status() < 300)
}

/// A whole piece of a stream. A site that drops the connection gets two more chances.
pub fn read_piece(url: &str, headers: &Headers, range: Option<&str>) -> Result<Vec<u8>> {
    let read = || -> Result<Vec<u8>> {
        let response = fetch(url, headers, range)?;
        if response.status() >= 300 {
            return fail(format!("the site answered {}", response.status()));
        }
        let length: Option<usize> = response.header("Content-Length").and_then(|length| length.parse().ok());
        let mut data = Vec::new();
        response.into_reader().take(MAX_PIECE).read_to_end(&mut data)?;
        if length.is_some_and(|length| length != data.len()) {
            fail("an unfinished piece")
        } else {
            Ok(data)
        }
    };
    read().or_else(|_| read()).or_else(|_| read())
}

/// The text of an HLS playlist, and the address its own addresses are relative to.
pub fn read_playlist(url: &str, headers: &Headers) -> Result<(String, Url)> {
    let response = fetch(url, headers, None)?;
    if response.status() >= 300 {
        return fail(format!("the site answered {}", response.status()));
    }
    let base = Url::parse(response.get_url()).map_err(|error| Failure(error.to_string()))?;
    let mut text = Vec::new();
    response.into_reader().take(MAX_PLAYLIST).read_to_end(&mut text)?;
    Ok((String::from_utf8_lossy(&text).into_owned(), base))
}
