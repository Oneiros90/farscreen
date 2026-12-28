//! The devices that play video over DLNA, and how to find them.

use crate::log;
use crate::util::{escape, fail, from_clock, to_clock, xml_all, xml_text, Failure, Flag, Result};
use socket2::SockRef;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

const SEARCH_TIME: Duration = Duration::from_secs(4);
/// How long a device gets to start a video.
const START_TIME: Duration = Duration::from_secs(25);
/// How long it may look stopped before it starts.
const SILENT_TIME: Duration = Duration::from_secs(18);
/// When to ask again: after a pause, some devices accept the first request and do nothing.
const ASK_AGAIN: Duration = Duration::from_secs(9);
/// How long a stuck device gets to answer again. Some need almost half a minute.
const STOP_TIME: Duration = Duration::from_secs(45);
/// What to look for: the devices that play, and any other, since some stop announcing that they play.
const WANTED: [&str; 2] = ["urn:schemas-upnp-org:device:MediaRenderer:1", "upnp:rootdevice"];
/// Where some TVs describe their player, even when they have stopped announcing it.
const USUAL_PLACE: &str = ":9197/dmr";
const SSDP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

/// What a device is asked to play.
pub struct Media {
    pub url: String,
    pub mime: &'static str,
    pub features: &'static str,
    pub title: String,
    pub duration: u64,
    /// The address of the subtitles of a video file. Streams name theirs in the playlist.
    pub captions: Option<String>,
    /// Whether this computer has to stay on.
    pub local: bool,
}

#[derive(Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: String,
    pub location: String,
    pub host: Ipv4Addr,
    controls: HashMap<String, String>,
}

pub struct State {
    pub name: String,
    pub is_error: bool,
}

fn agent(time: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(time)).redirects(0).build()
}

fn soap(url: &str, service: &str, action: &str, arguments: &[(&str, &str)]) -> Result<String> {
    let body: String = arguments.iter().map(|(name, value)| format!("<{name}>{}</{name}>", escape(value))).collect();
    let urn = format!("urn:schemas-upnp-org:service:{service}:1");
    let envelope = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{urn}\">{body}</u:{action}></s:Body></s:Envelope>"
    );
    let answer = agent(8)
        .post(url)
        .set("Content-Type", "text/xml; charset=\"utf-8\"")
        .set("SOAPACTION", &format!("\"{urn}#{action}\""))
        .send_string(&envelope);
    match answer {
        Ok(response) => Ok(response.into_string()?),
        Err(ureq::Error::Status(code, response)) => {
            let detail = xml_text(&response.into_string().unwrap_or_default(), "errorDescription");
            fail(format!("{action}: {}", if detail.is_empty() { format!("error {code}") } else { detail }))
        }
        Err(error) => fail(format!("{action}: {error}")),
    }
}

impl Device {
    /// Asks the device to describe itself.
    pub fn at(location: &str) -> Result<Device> {
        let answer = agent(4).get(location).call().map_err(|error| Failure(error.to_string()))?;
        let mut xml = Vec::new();
        answer.into_reader().take(1024 * 1024).read_to_end(&mut xml)?;
        Device::described(location, &String::from_utf8_lossy(&xml))
    }

    fn described(location: &str, xml: &str) -> Result<Device> {
        let here = Url::parse(location).map_err(|error| Failure(error.to_string()))?;
        let host: Ipv4Addr = here.host_str().and_then(|host| host.parse().ok()).ok_or(Failure("not a local address".into()))?;
        let base = Url::parse(&xml_text(xml, "URLBase")).unwrap_or(here.clone());
        let mut controls = HashMap::new();
        for service in xml_all(xml, "service") {
            let kind = xml_text(service, "serviceType");
            let Some(name) = kind.split(":service:").nth(1).and_then(|rest| rest.split(':').next()) else { continue };
            // A device may only name itself as the one to command.
            if let Some(url) = base.join(&xml_text(service, "controlURL")).ok().filter(|url| url.host_str() == here.host_str()) {
                controls.insert(name.to_string(), url.to_string());
            }
        }
        if !controls.contains_key("AVTransport") {
            return fail("not a player");
        }
        let or = |text: String, other: &str| if text.is_empty() { other.to_string() } else { text };
        let model = format!("{} {}", xml_text(xml, "manufacturer"), xml_text(xml, "modelName"));
        Ok(Device {
            id: or(xml_text(xml, "UDN"), location),
            name: or(xml_text(xml, "friendlyName"), &host.to_string()),
            model: model.trim().to_string(),
            location: location.to_string(),
            host,
            controls,
        })
    }

    fn plays_video(&self) -> bool {
        let formats = self.controls.get("ConnectionManager").map(|url| soap(url, "ConnectionManager", "GetProtocolInfo", &[]));
        match formats {
            Some(Ok(answer)) => xml_text(&answer, "Sink").contains("video/"),
            _ => true, // Better to list a device that does not say than to hide it
        }
    }

    pub fn ask(&self, action: &str, arguments: &[(&str, &str)]) -> Result<String> {
        let all: Vec<_> = [("InstanceID", "0")].iter().chain(arguments).copied().collect();
        soap(&self.controls["AVTransport"], "AVTransport", action, &all)
    }

    pub fn state(&self) -> Result<State> {
        let info = self.ask("GetTransportInfo", &[])?;
        Ok(State {
            name: xml_text(&info, "CurrentTransportState"),
            is_error: xml_text(&info, "CurrentTransportStatus") == "ERROR_OCCURRED",
        })
    }

    /// Where the video is, and how long it is, in seconds.
    pub fn position(&self) -> Result<(u64, u64)> {
        let info = self.ask("GetPositionInfo", &[])?;
        Ok((from_clock(&xml_text(&info, "RelTime")), from_clock(&xml_text(&info, "TrackDuration"))))
    }

    /// The title that whoever started the video gave it.
    pub fn title(&self) -> String {
        let info = self.ask("GetMediaInfo", &[]).unwrap_or_default();
        xml_text(&xml_text(&info, "CurrentURIMetaData"), "title")
    }

    pub fn seek(&self, position: u64) -> Result<String> {
        self.ask("Seek", &[("Unit", "REL_TIME"), ("Target", &to_clock(position))])
    }

    pub fn pause(&self) -> Result<String> {
        self.ask("Pause", &[])
    }

    pub fn resume(&self) -> Result<String> {
        self.ask("Play", &[("Speed", "1")])
    }

    pub fn stop(&self) {
        let _ = self.ask("Stop", &[]); // It fails when nothing is playing
    }

    /// Stops, and waits until a device still busy with the last video has let go of it.
    fn settle(&self) {
        let begun = Instant::now();
        loop {
            self.stop();
            if self.state().is_ok_and(|state| state.is_idle()) || begun.elapsed() > STOP_TIME {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    /// Plays something, and returns once it is really moving.
    pub fn start(&self, media: &Media, cancelled: &Flag) -> Result<()> {
        self.settle();
        let length = if media.duration > 0 { format!(" duration=\"{}\"", to_clock(media.duration)) } else { String::new() };
        // There is no standard for subtitles: these are the ways of Samsung, of others, and of the rest.
        let (mut names, mut marks, mut captions) = ("", String::new(), String::new());
        if let Some(url) = media.captions.as_deref().map(escape) {
            names = " xmlns:sec=\"http://www.sec.co.kr/\" xmlns:pv=\"http://www.pv.com/pvns/\"";
            marks = format!(" pv:subtitleFileType=\"SRT\" pv:subtitleFileUri=\"{url}\"");
            captions = format!(
                "<sec:CaptionInfo sec:type=\"srt\">{url}</sec:CaptionInfo><sec:CaptionInfoEx sec:type=\"srt\">{url}</sec:CaptionInfoEx>\
                 <res protocolInfo=\"http-get:*:text/srt:*\">{url}</res>"
            );
        }
        let details = format!(
            "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"{names}><item id=\"0\" parentID=\"-1\" restricted=\"1\">\
             <dc:title>{}</dc:title><upnp:class>object.item.videoItem.movie</upnp:class>\
             <res protocolInfo=\"http-get:*:{}:{}\"{length}{marks}>{}</res>{captions}</item></DIDL-Lite>",
            escape(&media.title),
            media.mime,
            media.features,
            escape(&media.url)
        );
        self.ask("SetAVTransportURI", &[("CurrentURI", &media.url), ("CurrentURIMetaData", &details)])?;
        let mut attempts = 0;
        // Some devices need a moment after the last video.
        while let Err(error) = self.resume() {
            attempts += 1;
            if attempts > 5 || cancelled.wait(Duration::from_secs(1)) {
                return Err(error);
            }
        }
        self.wait_until_moving(cancelled)
    }

    fn wait_until_moving(&self, cancelled: &Flag) -> Result<()> {
        let begun = Instant::now();
        let mut playing_since = None;
        let mut asked_again = false;
        while begun.elapsed() < START_TIME {
            if cancelled.wait(Duration::from_secs(1)) {
                return fail("cancelled");
            }
            let state = self.state()?;
            if state.name == "PLAYING" {
                // Some devices never tell the position: take a steady PLAYING as good.
                let since = *playing_since.get_or_insert_with(Instant::now);
                if self.position()?.0 > 0 || since.elapsed() > Duration::from_secs(12) {
                    return Ok(());
                }
                continue;
            }
            playing_since = None;
            let patience = if state.is_error { Duration::from_secs(3) } else { SILENT_TIME };
            if state.is_idle() && begun.elapsed() > patience {
                return fail(format!("the device refused it ({})", state.name));
            }
            if state.is_idle() && begun.elapsed() > ASK_AGAIN && !asked_again {
                asked_again = true;
                log!("asking to play again");
                let _ = self.resume(); // It may be starting just now
            }
        }
        fail("the device did not start it in time")
    }
}

impl State {
    pub fn is_idle(&self) -> bool {
        matches!(self.name.as_str(), "STOPPED" | "NO_MEDIA_PRESENT")
    }
}

/// The addresses of this computer on home and office networks, and whether others share that network.
fn local_addresses() -> Vec<(Ipv4Addr, bool)> {
    let mut found = Vec::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(address) = interface.addr {
            if address.ip.is_private() {
                // A VPN has a network of its own, with nobody to look for.
                found.push((address.ip, address.netmask != Ipv4Addr::BROADCAST));
            }
        }
    }
    found
}

/// Asks every player on the network to answer (SSDP), and reports those that play video as they turn up.
pub fn find(known: Vec<String>, on_found: impl Fn(Device) + Send + Sync + 'static) {
    let search = Arc::new(Search { on_found: Box::new(on_found), locations: Mutex::default(), ids: Mutex::default() });
    for location in known {
        let search = search.clone();
        // Not waited for: one that is off would keep the others.
        thread::spawn(move || search.inspect(&location));
    }
    let listeners: Vec<_> = local_addresses()
        .into_iter()
        .filter(|(_, shared)| *shared)
        .map(|(address, _)| {
            let search = search.clone();
            thread::spawn(move || {
                if let Err(error) = search.listen(address) {
                    log!("searching from {address}: {error}");
                }
            })
        })
        .collect();
    for listener in listeners {
        let _ = listener.join();
    }
}

struct Search {
    on_found: Box<dyn Fn(Device) + Send + Sync>,
    locations: Mutex<HashSet<String>>,
    ids: Mutex<HashSet<String>>,
}

impl Search {
    fn listen(self: &Arc<Self>, address: Ipv4Addr) -> Result<()> {
        let socket = UdpSocket::bind((address, 0))?;
        SockRef::from(&socket).set_multicast_if_v4(&address)?;
        socket.set_multicast_ttl_v4(2)?;
        socket.set_read_timeout(Some(Duration::from_millis(300)))?;
        let begun = Instant::now();
        let mut sent = 0;
        let mut workers = Vec::new();
        let mut buffer = [0; 8192];
        while begun.elapsed() < SEARCH_TIME {
            // Wi-Fi often loses multicast packets, so every address nearby is asked directly too.
            if sent < 2 && begun.elapsed() >= Duration::from_secs(sent) {
                sent += 1;
                let [a, b, c, _] = address.octets();
                for host in std::iter::once(SSDP).chain((1..255).map(|d| Ipv4Addr::new(a, b, c, d))) {
                    for wanted in WANTED {
                        let question = format!(
                            "M-SEARCH * HTTP/1.1\r\nHOST: {host}:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\n\
                             ST: {wanted}\r\n\r\n"
                        );
                        let _ = socket.send_to(question.as_bytes(), (host, 1900));
                        // It fails when nobody is there
                    }
                }
            }
            // Windows reports here the addresses where nobody is.
            let Ok((size, sender)) = socket.recv_from(&mut buffer) else { continue };
            let answer = String::from_utf8_lossy(&buffer[..size]);
            let Some(location) = location_of(&answer) else { continue };
            // A device may only announce itself.
            let host = Url::parse(&location).ok().and_then(|url| url.host_str()?.parse::<Ipv4Addr>().ok());
            if host.is_none_or(|host| host != sender.ip()) {
                continue;
            }
            for place in [location, format!("http://{}{USUAL_PLACE}", sender.ip())] {
                if self.locations.lock().unwrap().insert(place.clone()) {
                    let search = self.clone();
                    workers.push(thread::spawn(move || search.inspect(&place)));
                }
            }
        }
        for worker in workers {
            let _ = worker.join();
        }
        Ok(())
    }

    fn inspect(&self, location: &str) {
        match Device::at(location) {
            Ok(device) if device.plays_video() => {
                if self.ids.lock().unwrap().insert(device.id.clone()) {
                    (self.on_found)(device);
                }
            }
            Ok(_) => {}
            Err(_) if location.ends_with(USUAL_PLACE) => {} // Most devices have nothing there
            Err(error) => log!("skipped {location}: {error}"),
        }
    }
}

fn location_of(answer: &str) -> Option<String> {
    let (_, value) = answer.lines().filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("location"))?;
    Some(value.trim().to_string()).filter(|value| value.starts_with("http://"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESCRIPTION: &str = "<root><device><friendlyName>Living &amp; room</friendlyName><manufacturer>A</manufacturer>\
        <modelName>B</modelName><UDN>uuid:1</UDN><serviceList>\
        <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/control/1</controlURL></service>\
        <service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>http://10.0.0.9/x</controlURL></service>\
        </serviceList></device></root>";

    #[test]
    fn reads_a_description() {
        let device = Device::described("http://10.0.0.5:8000/device", DESCRIPTION).unwrap();
        assert_eq!((device.name.as_str(), device.model.as_str(), device.id.as_str()), ("Living & room", "A B", "uuid:1"));
        assert_eq!(device.controls["AVTransport"], "http://10.0.0.5:8000/control/1");
        // Another machine cannot be commanded in its place.
        assert!(!device.controls.contains_key("ConnectionManager"));
        assert!(Device::described("http://10.0.0.5/", "<root/>").is_err());
        assert!(Device::described("http://example.com/", DESCRIPTION).is_err());
    }

    #[test]
    fn reads_an_answer_to_a_search() {
        assert_eq!(location_of("HTTP/1.1 200 OK\r\nLocation: http://10.0.0.5/d\r\n\r\n").unwrap(), "http://10.0.0.5/d");
        assert!(location_of("HTTP/1.1 200 OK\r\nLOCATION: file:///etc/passwd\r\n\r\n").is_none());
    }
}
