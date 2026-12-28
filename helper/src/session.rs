//! One video on one device, from the click to the end.

use crate::captions::{self, Cue};
use crate::conversion::{probe, start_of, Codecs, Conversion};
use crate::device::{Device, Media};
use crate::hls::{best_of, first_piece, has_tracks, is_disguised, is_fragmented, readdress, with_captions, with_tracks};
use crate::log;
use crate::server::{Packaging, Server, HLS_MIME, SEEKABLE, STREAMED, TS_MIME};
use crate::site::{headers_of, is_hls, pick, resolve};
use crate::util::{fail, is_installed, to_clock, Flag, Result};
use crate::web::{is_readable, read_playlist, Headers, USER_AGENT};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use url::Url;

/// Sites offer more only in formats that many devices lack.
const MAX_HEIGHT: u64 = 1080;
const POLL: Duration = Duration::from_secs(5);
const MAX_RESUMES: u32 = 3;
/// What devices commonly decode in a file.
const FILE_PICTURES: [&str; 6] = ["h264", "hevc", "mpeg2video", "mpeg4", "vp8", "vp9"];
const FILE_TYPES: [(&str, &str); 8] = [
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("mkv", "video/x-mkv"),
    ("webm", "video/webm"),
    ("avi", "video/avi"),
    ("ts", TS_MIME),
    ("mpg", TS_MIME),
];

/// What the extension asks to play.
#[derive(Clone, Default)]
pub struct Job {
    pub url: String,
    /// hls, dash, file or page
    pub kind: String,
    pub title: String,
    pub duration: u64,
    pub referer: String,
    pub user_agent: String,
    pub audio: Option<String>,
    pub subtitles: Option<String>,
    /// Subtitles from elsewhere, instead of those of the video.
    pub captions: Vec<Cue>,
    /// Where to start from, in seconds.
    pub at: u64,
}

impl Job {
    pub fn from_message(video: &Value) -> Job {
        let text = |name: &str| video[name].as_str().unwrap_or("").to_string();
        let choice = |name: &str| Some(text(name)).filter(|id| !id.is_empty());
        Job {
            url: text("url"),
            kind: text("kind"),
            title: text("title"),
            referer: text("referer"),
            user_agent: text("userAgent"),
            duration: video["duration"].as_f64().unwrap_or(0.0) as u64,
            audio: choice("audio"),
            subtitles: choice("subtitles"),
            captions: captions::from_message(&video["captions"]),
            at: 0,
        }
    }

    fn headers(&self) -> Headers {
        let agent = if self.user_agent.is_empty() { USER_AGENT } else { &self.user_agent };
        let mut headers = vec![("User-Agent".to_string(), agent.to_string())];
        if !self.referer.is_empty() {
            headers.push(("Referer".into(), self.referer.clone()));
            if self.kind != "file" {
                headers.push(("Origin".into(), self.referer.trim_end_matches('/').into()));
            }
        }
        headers
    }
}

pub struct Session {
    pub job: Job,
    device: Device,
    cancelled: Flag,
    /// What is known of the video once it plays.
    playing: Mutex<Option<Playing>>,
    /// What this computer runs for the video. Dropping it frees everything.
    tools: Mutex<Tools>,
}

#[derive(Clone, Copy)]
struct Playing {
    can_seek: bool,
    duration: u64,
}

/// How a video is going, for the controls of the extension.
pub struct Status {
    /// playing, paused, idle, or busy, such as after a jump.
    pub state: &'static str,
    pub position: u64,
    /// 0 when it is not known, as for live streams.
    pub duration: u64,
    pub can_seek: bool,
    pub title: String,
}

impl Status {
    /// What a device is doing, whoever told it to.
    pub fn of(device: &Device) -> Result<Status> {
        let state = match device.state()?.name.as_str() {
            "PLAYING" => "playing",
            "PAUSED_PLAYBACK" => "paused",
            "STOPPED" | "NO_MEDIA_PRESENT" => "idle",
            _ => "busy",
        };
        if state == "idle" {
            return Ok(Status { state, position: 0, duration: 0, can_seek: false, title: String::new() });
        }
        let (position, duration) = device.position()?;
        Ok(Status { state, position, duration, can_seek: duration > 0, title: String::new() })
    }
}

#[derive(Default)]
struct Tools {
    server: Option<Arc<Server>>,
    conversion: Option<Running>,
    awake: Option<awake::Awake>,
}

struct Running(Arc<Conversion>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.stop();
    }
}

type Make = Box<dyn FnOnce(&Session) -> Result<Media>>;
type FindMore = Box<dyn FnOnce(&Session) -> Result<Vec<Way>>>;

/// A way to play the video.
enum Way {
    Try(&'static str, Make),
    /// Finding out more ways takes time, so it waits until the ones before have failed.
    More(FindMore),
}

fn way(name: &'static str, make: impl FnOnce(&Session) -> Result<Media> + 'static) -> Way {
    Way::Try(name, Box::new(make))
}

impl Session {
    pub fn new(device: Device, job: Job) -> Arc<Session> {
        Arc::new(Session { job, device, cancelled: Flag::default(), playing: Mutex::default(), tools: Mutex::default() })
    }

    /// Tries every way until one plays, and returns its name.
    pub fn start(self: &Arc<Self>, on_end: impl FnOnce() + Send + 'static) -> Result<&'static str> {
        let result = self.first_that_plays();
        match result {
            Ok((name, media)) => {
                *self.playing.lock().unwrap() = Some(Playing { can_seek: media.features == SEEKABLE, duration: media.duration });
                let session = self.clone();
                thread::spawn(move || {
                    if session.watch(media) {
                        session.close();
                        on_end();
                    }
                });
                Ok(name)
            }
            Err(error) => {
                self.close();
                Err(error)
            }
        }
    }

    fn first_that_plays(&self) -> Result<(&'static str, Media)> {
        self.tools.lock().unwrap().server = Some(Arc::new(Server::new(self.device.host)?));
        let mut ways = VecDeque::from(self.ways());
        let mut failures = Vec::new();
        while let Some(next) = ways.pop_front() {
            if self.cancelled.is_up() {
                return fail("cancelled");
            }
            let (name, make) = match next {
                Way::Try(name, make) => (name, make),
                Way::More(find) => {
                    match find(self) {
                        Ok(more) => more.into_iter().rev().for_each(|way| ways.push_front(way)),
                        Err(error) => {
                            log!("no luck: {error}");
                            failures.push(error.to_string());
                        }
                    }
                    continue;
                }
            };
            log!("trying: {name}");
            match make(self).and_then(|media| self.device.start(&media, &self.cancelled).map(|()| media)) {
                Ok(media) => {
                    log!("playing: {name}");
                    self.go_to(&media, self.job.at);
                    let mut tools = self.tools.lock().unwrap();
                    if media.local && !self.cancelled.is_up() {
                        tools.awake = awake::Awake::new();
                    }
                    return Ok((name, media));
                }
                Err(error) => {
                    log!("no luck: {error}");
                    failures.push(format!("{name}: {error}"));
                    self.tools.lock().unwrap().conversion = None;
                }
            }
        }
        fail(if failures.is_empty() { "nothing to play".into() } else { failures.join("; ") })
    }

    fn server(&self) -> Result<Arc<Server>> {
        self.tools.lock().unwrap().server.clone().map_or_else(|| fail("cancelled"), Ok)
    }

    /// How to play the video, from the lightest way to the one that suits any device.
    fn ways(&self) -> Vec<Way> {
        let (url, headers) = (self.job.url.clone(), self.job.headers());
        match self.job.kind.as_str() {
            "hls" => vec![Way::More(Box::new(move |session| session.hls_ways(url, headers, None)))],
            "file" => vec![Way::More(Box::new(move |session| Ok(session.file_ways(url, headers, None))))],
            "dash" => vec![way("converted", move |session| session.convert(vec![url], &headers, None, None))],
            _ => vec![Way::More(Box::new(move |session| session.page_ways(&url)))],
        }
    }

    fn media(&self, url: String, mime: &'static str, about: &Option<About>) -> Media {
        let (title, duration) = match about {
            Some(about) => (about.title.clone(), about.duration),
            None => (self.job.title.clone(), self.job.duration),
        };
        let title = if title.is_empty() { "Video".into() } else { title };
        Media { url, mime, features: SEEKABLE, title, duration, captions: None, local: true }
    }

    /// The address of a track with the subtitles from elsewhere, if there are any.
    fn track(&self, stream: &str, headers: &Headers) -> Result<Option<String>> {
        let cues = &self.job.captions;
        if cues.is_empty() {
            return Ok(None);
        }
        let server = self.server()?;
        // Their times count from the start of the video, but the clock of a stream may start anywhere.
        let start = start_of(&server.playlist(stream, headers, Packaging::Original));
        let text = server.captions(captions::vtt(cues, start), "subtitles.vtt", "text/vtt");
        Ok(Some(server.text(captions::playlist(&text, cues, self.job.duration))))
    }

    fn hls_ways(&self, url: String, headers: Headers, about: Option<About>) -> Result<Vec<Way>> {
        let (original, base) = read_playlist(&url, &headers)?;
        let audio = self.job.audio.as_deref();
        let playlist = with_tracks(&original, audio, self.job.subtitles.as_deref());
        let inputs = best_of(&playlist, &base, MAX_HEIGHT);
        // The pieces tell more than the playlist that lists the qualities.
        let pieces = if inputs[0] == base.as_str() {
            original.clone()
        } else {
            read_playlist(&inputs[0], &headers).map(|(text, _)| text).unwrap_or_default()
        };
        let address = base.join(first_piece(&pieces)).map(|url| url.path().to_string()).unwrap_or_default();
        // A device would take pieces with a false name for something else.
        let is_open = !is_disguised(&address) && is_readable(&url, &vec![]);
        let track = self.track(&inputs[0], &headers)?;
        let mut ways = Vec::new();
        if is_open {
            let about = about.clone();
            ways.push(if has_tracks(&original) || track.is_some() {
                let mut text = readdress(&playlist, |address, _| base.join(address).map_or_else(|_| address.into(), String::from));
                if let Some(track) = &track {
                    text = with_captions(&text, base.as_str(), track);
                }
                way("arranged", move |session| Ok(session.media(session.server()?.text(text), HLS_MIME, &about)))
            } else {
                let url = url.clone();
                way("direct", move |session| Ok(Media { local: false, ..session.media(url, HLS_MIME, &about) }))
            });
        }
        let mut relayed = Vec::new();
        // Some devices accept only some fragmented MP4s, while MPEG-TS suits them all.
        if is_fragmented(&pieces) && is_installed("ffmpeg") {
            relayed.push(("repackaged", playlist.clone(), Packaging::Ts, track.clone()));
        }
        relayed.push(("relayed", playlist, Packaging::Original, track.clone()));
        if self.job.subtitles.is_some() || track.is_some() {
            relayed.push(("relayed without subtitles", with_tracks(&original, audio, None), Packaging::Original, None));
        }
        for (name, playlist, packaging, track) in relayed {
            let (url, base, headers, about) = (url.clone(), base.clone(), headers.clone(), about.clone());
            let lists_pieces = !has_tracks(&playlist) && !playlist.contains("#EXT-X-STREAM-INF:");
            ways.push(way(name, move |session| {
                let server = session.server()?;
                // A list of pieces grows when the stream is live, so it is read again each time.
                let address = if lists_pieces {
                    let pieces = server.playlist(&url, &headers, packaging);
                    track.map_or(pieces.clone(), |track| server.text(with_captions(&playlist, &pieces, &track)))
                } else {
                    let text = server.relayed(&playlist, &base, &headers, packaging);
                    server.text(track.map_or(text.clone(), |track| with_captions(&text, "", &track)))
                };
                Ok(session.media(address, HLS_MIME, &about))
            }));
        }
        ways.push(way("converted", move |session| {
            // Through the server, where the pieces have their true names: ffmpeg refuses the others.
            let server = session.server()?;
            let inputs = inputs.iter().map(|url| server.playlist(url, &headers, Packaging::Original)).collect();
            session.convert(inputs, &vec![], None, about)
        }));
        Ok(ways)
    }

    fn file_ways(&self, url: String, headers: Headers, about: Option<About>) -> Vec<Way> {
        let codecs = probe(&url, &headers);
        let mut ways = Vec::new();
        if codecs.picture.is_empty() || FILE_PICTURES.contains(&codecs.picture.as_str()) {
            let path = Url::parse(&url).map(|url| url.path().to_ascii_lowercase()).unwrap_or_default();
            let (extension, mime) = FILE_TYPES.into_iter().find(|(end, _)| path.ends_with(&format!(".{end}"))).unwrap_or(FILE_TYPES[0]);
            let relayed = |name, cues: Vec<Cue>| {
                let (url, headers, about) = (url.clone(), headers.clone(), about.clone());
                way(name, move |session| {
                    let server = session.server()?;
                    let captions = (!cues.is_empty()).then(|| server.captions(captions::srt(&cues), "video.srt", "text/srt"));
                    let address = server.file(&url, &headers, mime, extension, captions.clone());
                    Ok(Media { captions, ..session.media(address, mime, &about) })
                })
            };
            if !self.job.captions.is_empty() {
                ways.push(relayed("relayed with subtitles", self.job.captions.clone()));
            }
            ways.push(relayed("relayed", vec![]));
        }
        ways.push(way("converted", move |session| session.convert(vec![url], &headers, Some(codecs), about)));
        ways
    }

    fn page_ways(&self, url: &str) -> Result<Vec<Way>> {
        let info = resolve(url)?;
        let is_live = info["is_live"] == true;
        let about = Some(About {
            title: info["title"].as_str().unwrap_or(&self.job.title).to_string(),
            duration: if is_live { 0 } else { info["duration"].as_f64().unwrap_or(0.0) as u64 },
        });
        let (whole, pair) = pick(&info, MAX_HEIGHT);
        let address = |format: &Value| format["url"].as_str().unwrap_or("").to_string();
        let mut ways = Vec::new();
        if let Some((picture, sound)) = pair {
            let (inputs, headers, about) = (vec![address(picture), address(sound)], headers_of(picture), about.clone());
            ways.push(way("joined", move |session| session.convert(inputs, &headers, None, about)));
        }
        if let Some(whole) = whole {
            let (url, headers, hls) = (address(whole), headers_of(whole), is_hls(whole));
            ways.push(Way::More(Box::new(move |session| {
                if hls {
                    session.hls_ways(url, headers, about)
                } else {
                    Ok(session.file_ways(url, headers, about))
                }
            })));
        }
        Ok(ways)
    }

    fn convert(&self, inputs: Vec<String>, headers: &Headers, codecs: Option<Codecs>, about: Option<About>) -> Result<Media> {
        if !is_installed("ffmpeg") {
            return fail("this video needs ffmpeg");
        }
        let mut codecs = codecs.unwrap_or_else(|| probe(&inputs[0], headers));
        if let Some(sound) = inputs.get(1) {
            codecs.sound = probe(sound, headers).sound;
        }
        let conversion = Conversion::start(&inputs, headers, &codecs, MAX_HEIGHT)?;
        let mut tools = self.tools.lock().unwrap();
        tools.conversion = Some(Running(conversion.clone()));
        let Some(server) = tools.server.clone() else { return fail("cancelled") };
        Ok(Media { features: STREAMED, ..self.media(server.conversion(conversion), TS_MIME, &about) })
    }

    fn go_to(&self, media: &Media, position: u64) {
        if position > 0 && media.features == SEEKABLE {
            if let Err(error) = self.device.seek(position) {
                log!("{error}");
            }
        }
    }

    /// Waits for the end, and resumes a video that the device drops half way. False if it was cancelled.
    fn watch(&self, media: Media) -> bool {
        let (mut at, mut length, mut resumes, mut quiet) = (0, 0, 0, 0);
        while !self.cancelled.wait(POLL) {
            let state = self.device.state();
            if let Ok(state) = &state {
                if matches!(state.name.as_str(), "PLAYING" | "PAUSED_PLAYBACK" | "TRANSITIONING") {
                    quiet = 0;
                    if let Ok((position, total)) = self.device.position() {
                        at = if position > 0 { position } else { at };
                        length = if total > 0 { total } else { length };
                    }
                    continue;
                }
            }
            quiet += 1;
            let is_broken = state.as_ref().is_ok_and(|state| state.is_error) && at > 0 && (length == 0 || at + 30 < length);
            if is_broken && media.features == SEEKABLE && resumes < MAX_RESUMES {
                resumes += 1;
                log!("the device stopped at {}, resuming", to_clock(at));
                match self.device.start(&media, &self.cancelled) {
                    Ok(()) => {
                        // A live stream goes on from now.
                        self.go_to(&media, if length > 0 { at } else { 0 });
                        continue;
                    }
                    Err(error) => log!("could not resume: {error}"),
                }
            }
            if quiet >= if state.is_ok() { 2 } else { 24 } {
                return !self.cancelled.is_up();
            }
        }
        false
    }

    /// Where the video is, or 0 when it is over.
    pub fn position(&self) -> u64 {
        if self.cancelled.is_up() {
            0
        } else {
            self.device.position().map_or(0, |(position, _)| position)
        }
    }

    fn playing(&self) -> Result<Playing> {
        self.playing.lock().unwrap().filter(|_| !self.cancelled.is_up()).map_or_else(|| fail("nothing is playing"), Ok)
    }

    pub fn status(&self) -> Result<Status> {
        let playing = self.playing()?;
        let mut status = Status::of(&self.device)?;
        if status.state == "idle" {
            status.state = "busy"; // Until `watch` is sure that it is over
        }
        // Of a video being converted, the device can only guess the length.
        if !playing.can_seek || status.duration == 0 {
            status.duration = playing.duration;
        }
        status.can_seek = playing.can_seek && status.duration > 0;
        Ok(status)
    }

    pub fn can_seek(&self) -> bool {
        self.playing().is_ok_and(|playing| playing.can_seek)
    }

    /// Whether this is about a device, which may have changed its name or its address, but hardly both.
    pub fn is_on(&self, id: &str, location: &str) -> bool {
        self.device.id == id || self.device.location == location
    }

    pub fn is_over(&self) -> bool {
        self.cancelled.is_up()
    }

    pub fn stop(&self) {
        self.close();
        self.device.stop();
    }

    /// Frees everything, leaving the device as it is.
    pub fn close(&self) {
        self.cancelled.raise();
        let tools = std::mem::take(&mut *self.tools.lock().unwrap());
        drop(tools);
    }
}

/// What a site says about its video.
#[derive(Clone)]
struct About {
    title: String,
    duration: u64,
}

/// Keeps the computer from falling asleep while it serves a video. The display may turn off.
mod awake {
    #[cfg(unix)]
    pub struct Awake(std::process::Child);

    #[cfg(unix)]
    impl Awake {
        pub fn new() -> Option<Awake> {
            let mut program;
            if cfg!(target_os = "macos") {
                program = crate::util::command("caffeinate");
                program.args(["-i", "-w", &std::process::id().to_string()]);
            } else {
                program = crate::util::command("systemd-inhibit");
                // Ends with this program, whose number it watches.
                let wait = format!("while kill -0 {} 2>/dev/null; do sleep 5; done", std::process::id());
                program.args(["--what=idle:sleep", "--who=Farscreen", "--why=Playing a video", "sh", "-c", &wait]);
            }
            program.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok().map(Awake)
        }
    }

    #[cfg(unix)]
    impl Drop for Awake {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(windows)]
    pub struct Awake(std::sync::mpsc::Sender<()>);

    #[cfg(windows)]
    impl Awake {
        pub fn new() -> Option<Awake> {
            #[link(name = "kernel32")]
            extern "system" {
                fn SetThreadExecutionState(flags: u32) -> u32;
            }
            const CONTINUOUS: u32 = 0x8000_0000;
            const SYSTEM_REQUIRED: u32 = 0x0000_0001;
            let (sender, receiver) = std::sync::mpsc::channel::<()>();
            // The request belongs to the thread that makes it, and lasts as long as the thread.
            std::thread::spawn(move || {
                unsafe { SetThreadExecutionState(CONTINUOUS | SYSTEM_REQUIRED) };
                let _ = receiver.recv(); // Ends when the sender is dropped
                unsafe { SetThreadExecutionState(CONTINUOUS) };
            });
            Some(Awake(sender))
        }
    }

    #[cfg(windows)]
    impl Drop for Awake {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A device that says it is paused at 1:05 of 2:00, and keeps what it is told.
    fn paused_device() -> (Device, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let location = format!("http://{}/", listener.local_addr().unwrap());
        let told = Arc::new(Mutex::new(Vec::new()));
        let log = told.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = String::new();
                let mut buffer = [0; 4096];
                while !request.starts_with("GET") && !request.contains("</s:Envelope>") {
                    let size = stream.read(&mut buffer).unwrap();
                    request.push_str(&String::from_utf8_lossy(&buffer[..size]));
                }
                let action = request.split_once("<u:").map_or("", |(_, rest)| rest.split(' ').next().unwrap());
                let body = match action {
                    "" => {
                        "<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/c</controlURL></service>"
                    }
                    "GetTransportInfo" => "<CurrentTransportState>PAUSED_PLAYBACK</CurrentTransportState>",
                    "GetMediaInfo" => {
                        "<CurrentURIMetaData>&lt;DIDL-Lite&gt;&lt;dc:title&gt;Tom &amp;amp; Jerry&lt;/dc:title&gt;&lt;/DIDL-Lite&gt;</CurrentURIMetaData>"
                    }
                    "GetPositionInfo" => "<TrackDuration>0:02:00</TrackDuration><RelTime>0:01:05</RelTime>",
                    _ => {
                        log.lock().unwrap().push(format!("{action} {}", crate::util::xml_text(&request, "Target")).trim().to_string());
                        ""
                    }
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (Device::at(&location).unwrap(), told)
    }

    #[test]
    fn controls_what_is_playing() {
        let (device, told) = paused_device();
        let session = Session::new(device, Job::default());
        assert!(session.status().is_err() && !session.can_seek());
        *session.playing.lock().unwrap() = Some(Playing { can_seek: true, duration: 0 });
        let status = session.status().unwrap();
        assert_eq!((status.state, status.position, status.duration, status.can_seek), ("paused", 65, 120, true));
        session.device.resume().unwrap();
        session.device.seek(75).unwrap();
        session.device.pause().unwrap();
        // A converted video has the length that the site gave, if any, and cannot jump.
        *session.playing.lock().unwrap() = Some(Playing { can_seek: false, duration: 90 });
        assert!(!session.can_seek());
        let status = session.status().unwrap();
        assert_eq!((status.duration, status.can_seek), (90, false));
        assert_eq!(*told.lock().unwrap(), ["Play", "Seek 0:01:15", "Pause"]);
        session.close();
        assert!(session.status().is_err() && session.is_over());
        // What someone else plays has a title too.
        let status = Status::of(&session.device).unwrap();
        assert_eq!((status.state, status.can_seek, session.device.title().as_str()), ("paused", true, "Tom & Jerry"));
    }

    #[test]
    fn reads_what_the_extension_asks() {
        let job = Job::from_message(
            &json!({ "url": "https://a.example/v", "kind": "hls", "referer": "https://b.example/", "duration": 61.5, "audio": "ita|Ita", "subtitles": "" }),
        );
        assert_eq!((job.duration, job.audio.as_deref(), job.subtitles.as_deref()), (61, Some("ita|Ita"), None));
        let headers = job.headers();
        assert!(headers.contains(&("Referer".into(), "https://b.example/".into())));
        assert!(headers.contains(&("Origin".into(), "https://b.example".into())));
        assert_eq!(Job::from_message(&json!({})).headers().len(), 1);
    }
}
