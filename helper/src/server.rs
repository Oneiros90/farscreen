//! Serves the video of one session to one device, at addresses nobody can guess.

use crate::conversion::{repackage, Conversion};
use crate::hls::{is_disguised, is_fragmented, readdress, repackaged, Part, Target};
use crate::log;
use crate::util::{fail, Result};
use crate::web::{fetch, read_piece, read_playlist, Headers};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use url::Url;

pub const SEEKABLE: &str = "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";
pub const STREAMED: &str = "DLNA.ORG_OP=00;DLNA.ORG_CI=1;DLNA.ORG_FLAGS=01700000000000000000000000000000";
pub const HLS_MIME: &str = "application/x-mpegURL";
pub const TS_MIME: &str = "video/mpeg";
const PIECE_MIME: &str = "video/mp2t";
const CHUNK: usize = 256 * 1024;
const MAX_HEAD: u64 = 64 * 1024;
/// A paused device keeps its connection.
const PAUSE: Duration = Duration::from_secs(3600);

#[derive(Clone)]
enum Route {
    /// A video file, passed on with the headers that DLNA players insist on, and the address of its subtitles.
    File(String, Arc<Headers>, &'static str, Option<String>),
    /// A piece of a stream, with its type when the site gives a false one.
    Piece(String, Arc<Headers>, Option<&'static str>),
    /// A fragment of an MP4 and its start, to repackage as MPEG-TS.
    Fragment(Part, Part, Arc<Headers>),
    /// An HLS playlist of the site, whose every address leads back here.
    Playlist(String, Arc<Headers>, Packaging),
    /// A playlist or subtitles made here, with their type.
    Text(String, &'static str),
    Conversion(Arc<Conversion>),
}

/// What to do with the pieces of a stream that are fragments of an MP4.
#[derive(Clone, Copy, PartialEq)]
pub enum Packaging {
    Original,
    Ts,
}

pub struct Server(Arc<Inner>);

struct Inner {
    base: String,
    address: SocketAddr,
    client: Ipv4Addr,
    routes: Mutex<HashMap<String, Route>>,
    /// The token given to each address, so that a playlist read again does not make new ones.
    tokens: Mutex<HashMap<String, String>>,
    /// The starts of the MP4s being repackaged, which every piece needs again.
    starts: Mutex<HashMap<Part, Arc<Vec<u8>>>>,
    closed: AtomicBool,
}

pub struct Request {
    stream: TcpStream,
    path: String,
    is_head: bool,
    range: Option<String>,
    keep_alive: bool,
}

impl Server {
    pub fn new(client: Ipv4Addr) -> Result<Server> {
        // The address of this computer on the way to the device.
        let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        probe.connect((client, 9))?;
        let listener = TcpListener::bind((probe.local_addr()?.ip(), 0))?;
        let address = listener.local_addr()?;
        let inner = Arc::new(Inner {
            base: format!("http://{address}"),
            address,
            client,
            routes: Mutex::default(),
            tokens: Mutex::default(),
            starts: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let server = inner.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                if server.is_closed() {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let server = server.clone();
                thread::spawn(move || {
                    // Devices drop connections all the time, so that is not worth a word.
                    let _ = server.serve(stream);
                });
            }
        });
        Ok(Server(inner))
    }

    pub fn file(&self, url: &str, headers: &Headers, mime: &'static str, extension: &str, captions: Option<String>) -> String {
        self.0.add(url, &format!("video.{extension}"), Route::File(url.into(), Arc::new(headers.clone()), mime, captions))
    }

    pub fn playlist(&self, url: &str, headers: &Headers, packaging: Packaging) -> String {
        self.0.playlist(url, &Arc::new(headers.clone()), packaging)
    }

    pub fn text(&self, text: String) -> String {
        self.0.add(&text.clone(), "video.m3u8", Route::Text(text, HLS_MIME))
    }

    pub fn captions(&self, text: String, name: &str, mime: &'static str) -> String {
        self.0.add(&text.clone(), name, Route::Text(text, mime))
    }

    /// A playlist rearranged here, whose every address leads back here.
    pub fn relayed(&self, playlist: &str, base: &Url, headers: &Headers, packaging: Packaging) -> String {
        self.0.rewrite(playlist, base, &Arc::new(headers.clone()), packaging)
    }

    pub fn conversion(&self, conversion: Arc<Conversion>) -> String {
        self.0.add(&format!("{:p}", Arc::as_ptr(&conversion)), "video.ts", Route::Conversion(conversion))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Relaxed);
        self.0.routes.lock().unwrap().clear();
        let _ = TcpStream::connect_timeout(&self.0.address, Duration::from_secs(1));
        // Wakes the listener
    }
}

fn token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Inner {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    fn add(&self, key: &str, name: &str, route: Route) -> String {
        let token = self.tokens.lock().unwrap().entry(key.to_string()).or_insert_with(token).clone();
        self.routes.lock().unwrap().insert(token.clone(), route);
        format!("{}/{token}/{name}", self.base)
    }

    fn playlist(&self, url: &str, headers: &Arc<Headers>, packaging: Packaging) -> String {
        let key = if packaging == Packaging::Ts { format!("ts {url}") } else { url.to_string() };
        self.add(&key, "video.m3u8", Route::Playlist(url.into(), headers.clone(), packaging))
    }

    fn rewrite(&self, playlist: &str, base: &Url, headers: &Arc<Headers>, packaging: Packaging) -> String {
        let full = |address: &str| base.join(address).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
        if packaging == Packaging::Ts {
            let made = repackaged(playlist, |start, piece| {
                let full =
                    |part: &Part| Part { address: full(&part.address).map_or_else(String::new, String::from), range: part.range.clone() };
                let (start, piece) = (full(start), full(piece));
                self.add(&format!("{start:?} {piece:?}"), "piece.ts", Route::Fragment(start, piece, headers.clone()))
            });
            if let Some(made) = made {
                return made;
            }
        }
        let is_fragmented = is_fragmented(playlist);
        readdress(playlist, |address, target| {
            let Some(url) = full(address) else {
                return address.to_string(); // Keys written in the playlist stay as they are
            };
            if target == Target::Playlist || url.path().to_ascii_lowercase().ends_with(".m3u8") {
                return self.playlist(url.as_str(), headers, packaging);
            }
            let true_name = match target {
                Target::Start => Some(("start.mp4", "video/mp4")),
                Target::Piece if is_fragmented => Some(("piece.m4s", "video/mp4")),
                Target::Piece => Some(("piece.ts", PIECE_MIME)),
                _ => None,
            };
            if let Some((name, mime)) = true_name.filter(|_| is_disguised(url.path())) {
                return self.add(url.as_str(), name, Route::Piece(url.to_string(), headers.clone(), Some(mime)));
            }
            let name: String = url
                .path()
                .rsplit('/')
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                .collect();
            let name = if name.is_empty() { "piece" } else { &name[name.len().saturating_sub(40)..] };
            self.add(url.as_str(), name, Route::Piece(url.to_string(), headers.clone(), None))
        })
    }

    fn serve(&self, stream: TcpStream) -> Result<()> {
        // The converter on this computer reads from here too.
        let is_client = [IpAddr::V4(self.client), self.address.ip()].contains(&stream.peer_addr()?.ip());
        stream.set_read_timeout(Some(PAUSE))?;
        stream.set_write_timeout(Some(PAUSE))?;
        stream.set_nodelay(true)?;
        let mut reader = BufReader::new(stream.try_clone()?);
        while let Some(mut request) = Request::read(&mut reader, &stream)? {
            let token = request.path.split('/').nth(1).unwrap_or("");
            let route = self.routes.lock().unwrap().get(token).cloned().filter(|_| is_client);
            match route {
                None => request.reply(404, &[("Content-Length", "0")])?,
                Some(Route::Text(text, mime)) => request.send_text(&text, mime)?,
                Some(Route::Playlist(url, headers, packaging)) => match read_playlist(&url, &headers) {
                    Ok((text, base)) => request.send_text(&self.rewrite(&text, &base, &headers, packaging), HLS_MIME)?,
                    Err(error) => {
                        log!("reading a playlist: {error}");
                        request.reply(502, &[("Content-Length", "0")])?;
                    }
                },
                Some(Route::Piece(url, headers, mime)) => self.relay(&mut request, &url, &headers, mime, &[])?,
                Some(Route::Fragment(start, piece, headers)) => self.send_fragment(&mut request, &start, &piece, &headers)?,
                Some(Route::File(url, headers, mime, captions)) => {
                    let captions = ("CaptionInfo.sec", captions.as_deref().unwrap_or(""));
                    let more = [("contentFeatures.dlna.org", SEEKABLE), ("transferMode.dlna.org", "Streaming"), captions];
                    self.relay(&mut request, &url, &headers, Some(mime), &more)?;
                }
                Some(Route::Conversion(conversion)) => conversion.serve(&mut request)?,
            }
            if !request.keep_alive || self.is_closed() {
                break;
            }
        }
        Ok(())
    }

    fn send_fragment(&self, request: &mut Request, start: &Part, piece: &Part, headers: &Headers) -> Result<()> {
        if !request.wants_body() {
            request.close_after(); // Its length is not known yet
            return request.reply(200, &[("Content-Type", PIECE_MIME)]);
        }
        let known = self.starts.lock().unwrap().get(start).cloned();
        let read = |part: &Part| read_piece(&part.address, headers, part.range.as_deref());
        let made = known.map_or_else(|| read(start).map(Arc::new), Ok).and_then(|data| {
            self.starts.lock().unwrap().insert(start.clone(), data.clone());
            repackage(&data, &read(piece)?)
        });
        match made {
            Ok(data) => {
                request.reply(200, &[("Content-Type", PIECE_MIME), ("Content-Length", &data.len().to_string())])?;
                request.send(&data)
            }
            Err(error) => {
                log!("repackaging: {error}");
                request.reply(502, &[("Content-Length", "0")])
            }
        }
    }

    /// Passes a web file on, and picks up where it left off if the site drops the connection.
    fn relay(&self, request: &mut Request, url: &str, headers: &Headers, mime: Option<&str>, more: &[(&str, &str)]) -> Result<()> {
        let mut answer = match fetch(url, headers, request.range.as_deref()) {
            Ok(answer) => answer,
            Err(error) => {
                log!("the site does not answer: {error}");
                return request.reply(502, &[("Content-Length", "0")]);
            }
        };
        if answer.status() >= 300 {
            return request.reply(answer.status(), &[("Content-Length", "0")]);
        }
        let get = |name: &str| answer.header(name).unwrap_or("").to_string();
        let (length, range, kind) = (get("Content-Length"), get("Content-Range"), get("Content-Type"));
        let mut left: Option<u64> = length.parse().ok();
        let mut first: u64 = range.strip_prefix("bytes ").and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
        let mut reply = vec![
            ("Content-Type", mime.unwrap_or(&kind)),
            ("Content-Length", &length),
            ("Content-Range", &range),
            ("Accept-Ranges", "bytes"),
        ];
        reply.extend(more);
        request.keep_alive &= left.is_some();
        request.reply(answer.status(), &reply)?;
        if request.is_head {
            return Ok(());
        }
        let mut buffer = vec![0; CHUNK];
        let mut failures = 0;
        loop {
            let mut body = answer.into_reader();
            while left != Some(0) && !self.is_closed() {
                let limit = left.map_or(CHUNK, |left| CHUNK.min(usize::try_from(left).unwrap_or(CHUNK)));
                match body.read(&mut buffer[..limit]) {
                    Ok(0) => break,
                    Ok(size) => {
                        request.stream.write_all(&buffer[..size])?;
                        first += size as u64;
                        left = left.map(|left| left - size as u64);
                        failures = 0;
                    }
                    Err(error) => {
                        log!("the site dropped the connection: {error}");
                        break;
                    }
                }
            }
            let Some(rest) = left.filter(|left| *left > 0) else { return Ok(()) };
            answer = loop {
                failures += 1;
                if failures > 6 || self.is_closed() {
                    return fail("the site stopped answering");
                }
                thread::sleep(Duration::from_secs(failures.min(5)));
                match fetch(url, headers, Some(&format!("bytes={first}-{}", first + rest - 1))) {
                    Ok(answer) if answer.status() == 206 => break answer,
                    Ok(answer) if answer.status() < 300 => return fail("the site cannot resume"),
                    Ok(answer) => log!("retrying: the site answered {}", answer.status()),
                    Err(error) => log!("retrying: {error}"),
                }
            };
        }
    }
}

impl Request {
    /// The next request on a connection, or None at its end.
    fn read(reader: &mut BufReader<TcpStream>, stream: &TcpStream) -> Result<Option<Request>> {
        let mut head = reader.take(MAX_HEAD);
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let mut parts = line.split_whitespace();
        let (method, path, version) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if !matches!(method, "GET" | "HEAD") {
            return fail("not a request to read");
        }
        let mut request = Request {
            stream: stream.try_clone()?,
            path: path.to_string(),
            is_head: method == "HEAD",
            range: None,
            keep_alive: version == "HTTP/1.1",
        };
        loop {
            let mut line = String::new();
            if head.read_line(&mut line)? == 0 {
                return fail("an unfinished request");
            }
            let Some((name, value)) = line.trim().split_once(':') else { return Ok(Some(request)) };
            if name.eq_ignore_ascii_case("range") {
                request.range = Some(value.trim().to_string());
            } else if name.eq_ignore_ascii_case("connection") && value.trim().eq_ignore_ascii_case("close") {
                request.keep_alive = false;
            }
        }
    }

    /// Where the device wants to start from.
    pub fn first_byte(&self) -> u64 {
        self.range.as_ref().and_then(|range| range.strip_prefix("bytes=")?.split('-').next()?.parse().ok()).unwrap_or(0)
    }

    pub fn wants_body(&self) -> bool {
        !self.is_head
    }

    pub fn close_after(&mut self) {
        self.keep_alive = false;
    }

    /// Sends the status and the headers that have a value.
    pub fn reply(&mut self, status: u16, headers: &[(&str, &str)]) -> Result<()> {
        let mut head = format!("HTTP/1.1 {status} {}\r\n", if status < 300 { "OK" } else { "Error" });
        for (name, value) in headers.iter().filter(|(_, value)| !value.is_empty()) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(if self.keep_alive { "\r\n" } else { "Connection: close\r\n\r\n" });
        Ok(self.stream.write_all(head.as_bytes())?)
    }

    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        Ok(self.stream.write_all(data)?)
    }

    fn send_text(&mut self, text: &str, mime: &str) -> Result<()> {
        self.reply(200, &[("Content-Type", mime), ("Content-Length", &text.len().to_string()), ("Cache-Control", "no-cache")])?;
        if self.wants_body() {
            self.send(text.as_bytes())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web;

    /// A site that insists on a referer, and drops the first connection half way.
    fn site(data: Arc<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for (turn, stream) in listener.incoming().enumerate() {
                let stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    reader.read_line(&mut head).unwrap();
                }
                let mut request = Request { stream, path: String::new(), is_head: false, range: None, keep_alive: false };
                if !head.contains("Referer: https://a.example/\r\n") {
                    request.reply(403, &[("Content-Length", "0")]).unwrap();
                    continue;
                }
                request.range = head.lines().find_map(|line| line.strip_prefix("Range: ")).map(String::from);
                let first = request.first_byte() as usize;
                let range = format!("bytes {first}-{}/{}", data.len() - 1, data.len());
                let status = if request.range.is_some() { 206 } else { 200 };
                let length = (data.len() - first).to_string();
                request.reply(status, &[("Content-Length", &length), ("Content-Range", if status == 206 { &range } else { "" })]).unwrap();
                let end = if turn == 0 { 300_000 } else { data.len() };
                let _ = request.send(&data[first..end]);
            }
        });
        format!("http://{address}/v.mp4")
    }

    #[test]
    fn a_file_survives_a_dropped_connection() {
        let data: Arc<Vec<u8>> = Arc::new((0..1_000_000u32).map(|n| (n % 251) as u8).collect());
        let url = site(data.clone());
        let server = Server::new(Ipv4Addr::LOCALHOST).unwrap();
        let address =
            server.file(&url, &vec![("Referer".into(), "https://a.example/".into())], "video/mp4", "mp4", Some("http://c/s.srt".into()));
        let answer = web::fetch(&address, &vec![], None).unwrap();
        assert_eq!(answer.header("contentFeatures.dlna.org"), Some(SEEKABLE));
        assert_eq!(answer.header("Content-Type"), Some("video/mp4"));
        assert_eq!(answer.header("CaptionInfo.sec"), Some("http://c/s.srt"));
        let mut received = Vec::new();
        answer.into_reader().read_to_end(&mut received).unwrap();
        assert!(received == *data);
        // A refusal is passed on.
        assert_eq!(web::fetch(&server.file(&url, &vec![], "video/mp4", "mp4", None), &vec![], None).unwrap().status(), 403);
    }

    #[test]
    fn only_known_addresses_and_the_device_are_served() {
        let server = Server::new(Ipv4Addr::LOCALHOST).unwrap();
        let address = server.text("#EXTM3U\n".into());
        let answer = web::fetch(&address, &vec![], None).unwrap();
        assert_eq!((answer.status(), answer.into_string().unwrap().as_str()), (200, "#EXTM3U\n"));
        assert_eq!(web::fetch(&format!("{}/guess/video.mp4", server.0.base), &vec![], None).unwrap().status(), 404);
        server.0.routes.lock().unwrap().clear();
        assert_eq!(web::fetch(&address, &vec![], None).unwrap().status(), 404);
    }

    #[test]
    fn a_playlist_read_again_keeps_its_addresses() {
        let server = Server::new(Ipv4Addr::LOCALHOST).unwrap();
        let base = Url::parse("https://a.example/v/m").unwrap();
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"data:text/plain,1\"\n#EXTINF:4,\n1.ts?k=1\n#EXTINF:4,\nlist.m3u8\n";
        let first = server.0.rewrite(text, &base, &Arc::default(), Packaging::Original);
        assert_eq!(first, server.0.rewrite(text, &base, &Arc::default(), Packaging::Original));
        let lines: Vec<_> = first.lines().collect();
        assert!(lines[1].contains("data:text/plain,1"));
        assert!(lines[3].starts_with(&server.0.base) && lines[3].ends_with("/1.ts"));
        assert!(lines[5].ends_with("/video.m3u8"));
    }

    #[test]
    fn disguised_pieces_get_their_name_back() {
        let server = Server::new(Ipv4Addr::LOCALHOST).unwrap();
        let base = Url::parse("https://a.example/v/m").unwrap();
        let ends = |text: &str, packaging| -> Vec<String> {
            let made = server.0.rewrite(text, &base, &Arc::default(), packaging);
            made.lines().filter(|line| line.contains("http")).map(|line| line.rsplit('/').next().unwrap().to_string()).collect()
        };
        let fragments = "#EXTM3U\n#EXT-X-MAP:URI=\"i.gif\"\n#EXTINF:4,\n1.webp\n#EXTINF:4,\n2.mp4\n";
        assert_eq!(ends(fragments, Packaging::Original), ["start.mp4\"", "piece.m4s", "2.mp4"]);
        assert_eq!(ends(fragments, Packaging::Ts), ["piece.ts", "piece.ts"]);
        assert_eq!(ends("#EXTM3U\n#EXTINF:4,\n1.png\n", Packaging::Ts), ["piece.ts"]);
    }
}
