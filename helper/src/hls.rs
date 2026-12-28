//! Reading and rearranging HLS playlists.

use url::Url;

/// The attributes of a tag, in order: name and value as written, quotes included.
fn attributes(line: &str) -> Vec<(&str, &str)> {
    let mut rest = line.split_once(':').map_or("", |(_, list)| list);
    let mut found = Vec::new();
    while let Some((name, tail)) = rest.split_once('=') {
        let end = match tail.strip_prefix('"') {
            Some(quoted) => quoted.find('"').map_or(tail.len(), |at| at + 2),
            None => tail.find(',').unwrap_or(tail.len()),
        };
        found.push((name.trim_start_matches(',').trim(), &tail[..end]));
        rest = &tail[end..];
    }
    found
}

fn with_attributes(line: &str, list: &[(&str, &str)]) -> String {
    let tag = line.split(':').next().unwrap_or(line);
    let list: Vec<_> = list.iter().map(|(name, value)| format!("{name}={value}")).collect();
    format!("{tag}:{}", list.join(","))
}

fn attribute<'a>(line: &'a str, name: &str) -> &'a str {
    attributes(line).into_iter().find(|(n, _)| *n == name).map_or("", |(_, value)| value.trim_matches('"'))
}

fn is_track(line: &str, kind: &str) -> bool {
    line.starts_with("#EXT-X-MEDIA:") && attribute(line, "TYPE") == kind
}

/// Names a track the way detect.js does.
fn track_id(line: &str) -> String {
    format!("{}|{}", attribute(line, "LANGUAGE"), attribute(line, "NAME"))
}

fn mark(line: &str, chosen: bool) -> String {
    let answer = if chosen { "YES" } else { "NO" };
    let mut list = attributes(line);
    list.retain(|(name, _)| !matches!(*name, "DEFAULT" | "AUTOSELECT"));
    list.extend([("DEFAULT", answer), ("AUTOSELECT", answer)]);
    with_attributes(line, &list)
}

pub fn has_tracks(playlist: &str) -> bool {
    playlist.contains("#EXT-X-MEDIA:")
}

/// The playlist with the chosen sound first, and no subtitles but the chosen ones:
/// some TVs hang on a stream that has two.
pub fn with_tracks(playlist: &str, audio: Option<&str>, subtitles: Option<&str>) -> String {
    let lines: Vec<&str> = playlist.lines().map(str::trim).collect();
    let is_chosen = |line: &str, id: Option<&str>| id.is_some_and(|id| track_id(line) == id);
    let sounds: Vec<&str> = lines.iter().copied().filter(|line| is_track(line, "AUDIO")).collect();
    let (chosen, others): (Vec<&str>, Vec<&str>) = sounds.iter().partition(|line| is_chosen(line, audio));
    let sounds: Vec<String> = if chosen.is_empty() {
        sounds.iter().map(|line| line.to_string()).collect()
    } else {
        chosen.iter().map(|line| mark(line, true)).chain(others.iter().map(|line| mark(line, false))).collect()
    };
    let mut sounds = sounds.into_iter();
    let text = lines.iter().position(|line| is_track(line, "SUBTITLES") && is_chosen(line, subtitles));

    let mut result = String::new();
    for (at, line) in lines.iter().enumerate() {
        let line = if is_track(line, "SUBTITLES") {
            if text != Some(at) {
                continue;
            }
            mark(line, true)
        } else if is_track(line, "AUDIO") {
            sounds.next().unwrap_or_default()
        } else if line.starts_with("#EXT-X-STREAM-INF:") {
            let mut list = attributes(line);
            list.retain(|(name, _)| *name != "SUBTITLES");
            let group = text.map(|at| format!("\"{}\"", attribute(lines[at], "GROUP-ID")));
            list.extend(group.as_deref().map(|group| ("SUBTITLES", group)));
            with_attributes(line, &list)
        } else {
            line.to_string()
        };
        result.push_str(&line);
        result.push('\n');
    }
    result
}

/// The playlist with a track of subtitles from elsewhere, to which `with_tracks` has left no other.
/// `address` is that of the playlist itself: one that only lists pieces needs another over it to have tracks.
pub fn with_captions(playlist: &str, address: &str, captions: &str) -> String {
    let track = format!(
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"farscreen\",NAME=\"Farscreen\",LANGUAGE=\"und\",DEFAULT=YES,AUTOSELECT=YES,FORCED=NO,URI=\"{captions}\""
    );
    if !playlist.contains("#EXT-X-STREAM-INF:") {
        return format!("#EXTM3U\n{track}\n#EXT-X-STREAM-INF:BANDWIDTH=8000000,SUBTITLES=\"farscreen\"\n{address}\n");
    }
    let mut result = String::new();
    let mut track = Some(track);
    for line in playlist.lines().map(str::trim) {
        if line.starts_with("#EXT-X-STREAM-INF:") {
            result.extend(track.take().map(|track| track + "\n"));
            let mut list = attributes(line);
            list.retain(|(name, _)| *name != "SUBTITLES");
            list.push(("SUBTITLES", "\"farscreen\""));
            result.push_str(&with_attributes(line, &list));
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    result
}

/// What an address in a playlist leads to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Playlist,
    Piece,
    /// What comes before the first piece of a fragmented MP4.
    Start,
    /// Such as a key.
    Other,
}

/// Changes every address in a playlist.
pub fn readdress(playlist: &str, mut change: impl FnMut(&str, Target) -> String) -> String {
    let mut result = String::new();
    let mut next = Target::Piece;
    for line in playlist.lines().map(str::trim) {
        if line.starts_with('#') {
            let target = match line.split(':').next() {
                Some("#EXT-X-MEDIA" | "#EXT-X-I-FRAME-STREAM-INF") => Target::Playlist,
                Some("#EXT-X-MAP") => Target::Start,
                Some("#EXT-X-PART" | "#EXT-X-PRELOAD-HINT") => Target::Piece,
                _ => Target::Other,
            };
            let address = attribute(line, "URI");
            if address.is_empty() {
                result.push_str(line);
            } else {
                let changed = format!("\"{}\"", change(address, target));
                let mut list = attributes(line);
                for (name, value) in &mut list {
                    if *name == "URI" {
                        *value = &changed;
                    }
                }
                result.push_str(&with_attributes(line, &list));
            }
            if line.starts_with("#EXT-X-STREAM-INF:") {
                next = Target::Playlist;
            }
        } else if !line.is_empty() {
            result.push_str(&change(line, next));
            next = Target::Piece;
        }
        result.push('\n');
    }
    result
}

/// Whether a site names its pieces as something else, such as images. Devices go by the name.
pub fn is_disguised(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or("");
    name.rsplit_once('.').is_some_and(|(_, end)| {
        [
            "jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "svg", "ico", "css", "js", "html", "htm", "txt", "json", "xml", "woff",
            "woff2", "pdf",
        ]
        .contains(&end.to_ascii_lowercase().as_str())
    })
}

/// Whether the pieces are fragments of an MP4 rather than MPEG-TS.
pub fn is_fragmented(playlist: &str) -> bool {
    playlist.lines().any(|line| line.trim().starts_with("#EXT-X-MAP:"))
}

/// The first piece of a playlist.
pub fn first_piece(playlist: &str) -> &str {
    playlist.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with('#')).unwrap_or("")
}

/// A part of a file: its address, and the range of bytes when it is not the whole file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Part {
    pub address: String,
    pub range: Option<String>,
}

impl Part {
    /// The range is written as length@start. Without a start, it follows the part before.
    fn new(address: &str, range: &str, follows: u64) -> (Part, u64) {
        let (length, start) = range.split_once('@').unwrap_or((range, ""));
        let start = start.parse().unwrap_or(follows);
        let end = length.parse().map_or(0, |length: u64| start + length);
        let range = (end > start).then(|| format!("bytes={start}-{}", end - 1));
        (Part { address: address.to_string(), range }, end)
    }
}

/// The same playlist with the pieces that `change` makes out of fragments and their start.
/// None when they cannot be taken apart, because they are encrypted or have no start.
pub fn repackaged(playlist: &str, mut change: impl FnMut(&Part, &Part) -> String) -> Option<String> {
    let mut result = String::new();
    let mut start = None;
    let (mut range, mut end) = ("", 0);
    for line in playlist.lines().map(str::trim) {
        let (tag, value) = line.split_once(':').unwrap_or((line, ""));
        match tag {
            "#EXT-X-MAP" => start = Some(Part::new(attribute(line, "URI"), attribute(line, "BYTERANGE"), 0).0),
            "#EXT-X-BYTERANGE" => range = value,
            "#EXT-X-KEY" if attribute(line, "METHOD") != "NONE" => return None,
            // These name parts of the pieces, for the players that want the last seconds of a live stream.
            "#EXT-X-PART" | "#EXT-X-PART-INF" | "#EXT-X-PRELOAD-HINT" | "#EXT-X-SERVER-CONTROL" | "#EXT-X-KEY" => {}
            _ if line.is_empty() => {}
            _ => {
                if line.starts_with('#') {
                    result.push_str(line);
                } else {
                    let piece;
                    (piece, end) = Part::new(line, range, end);
                    range = "";
                    result.push_str(&change(start.as_ref()?, &piece));
                }
                result.push('\n');
            }
        }
    }
    start.map(|_| result)
}

/// The playlists to convert: the best picture, and its sound when that is separate.
pub fn best_of(playlist: &str, base: &Url, max_height: u64) -> Vec<String> {
    let full = |address: &str| base.join(address).map_or_else(|_| address.to_string(), String::from);
    let mut sounds: Vec<(&str, String, bool)> = Vec::new();
    let mut best: Option<((u64, u64), String, &str)> = None;
    let mut waiting = None;
    for line in playlist.lines().map(str::trim) {
        if is_track(line, "AUDIO") && !attribute(line, "URI").is_empty() {
            let sound = (attribute(line, "GROUP-ID"), full(attribute(line, "URI")), attribute(line, "DEFAULT") == "YES");
            match sounds.iter_mut().find(|(group, ..)| *group == sound.0) {
                None => sounds.push(sound),
                Some(known) if sound.2 && !known.2 => *known = sound,
                Some(_) => {}
            }
        } else if line.starts_with("#EXT-X-STREAM-INF:") {
            let height = attribute(line, "RESOLUTION").split_once('x').and_then(|(_, h)| h.parse().ok()).unwrap_or(0);
            let height = if height <= max_height { height } else { 0 };
            waiting = Some(((height, attribute(line, "BANDWIDTH").parse().unwrap_or(0)), attribute(line, "AUDIO")));
        } else if !line.is_empty() && !line.starts_with('#') {
            if let Some((rank, group)) = waiting.take() {
                if best.as_ref().is_none_or(|(known, ..)| rank > *known) {
                    best = Some((rank, full(line), group));
                }
            }
        }
    }
    let Some((_, picture, group)) = best else { return vec![base.to_string()] };
    let sound = sounds.into_iter().find(|(name, ..)| *name == group).map(|(_, address, _)| address);
    std::iter::once(picture).chain(sound).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_subtitles_from_elsewhere() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"a,b\"\nhigh\n#EXT-X-STREAM-INF:BANDWIDTH=5\nlow\n";
        let made = with_captions(master, "http://a/m", "http://c/s");
        let lines: Vec<_> = made.lines().collect();
        assert!(lines[1].starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES") && lines[1].ends_with("URI=\"http://c/s\""));
        assert_eq!(lines[2], "#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"a,b\",SUBTITLES=\"farscreen\"");
        assert_eq!((lines[3], lines[5], lines.len()), ("high", "low", 6));
        assert!(with_captions("#EXTM3U\n#EXTINF:4,\n1.ts\n", "http://a/m", "http://c/s").ends_with("SUBTITLES=\"farscreen\"\nhttp://a/m\n"));
    }

    const MASTER: &str = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Ita",DEFAULT=YES,AUTOSELECT=YES,LANGUAGE="ita",URI="ita?t=1"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Eng, dubbed",DEFAULT=NO,LANGUAGE="eng",URI="eng?t=1"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",NAME="Eng",LANGUAGE="eng",URI="sub-eng"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",NAME="Ita",LANGUAGE="ita",URI="sub-ita"
#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS="avc1.64001f,mp4a.40.2",RESOLUTION=1280x720,AUDIO="a",SUBTITLES="s"
hd?t=1
#EXT-X-STREAM-INF:BANDWIDTH=5,RESOLUTION=640x360,AUDIO="a",SUBTITLES="s"
low?t=1
"#;

    fn base() -> Url {
        Url::parse("https://a.example/v/m").unwrap()
    }

    #[test]
    fn converts_the_best_picture_with_its_sound() {
        assert_eq!(best_of(MASTER, &base(), 1080), ["https://a.example/v/hd?t=1", "https://a.example/v/ita?t=1"]);
        assert_eq!(best_of(MASTER, &base(), 480), ["https://a.example/v/low?t=1", "https://a.example/v/ita?t=1"]);
        assert_eq!(best_of("#EXTM3U\n#EXTINF:4,\n1.ts\n", &base(), 1080), ["https://a.example/v/m"]);
    }

    #[test]
    fn keeps_only_the_chosen_tracks() {
        let plain = with_tracks(MASTER, None, None);
        assert!(!plain.contains("SUBTITLES"));
        assert!(plain.contains(r#"CODECS="avc1.64001f,mp4a.40.2",RESOLUTION=1280x720"#));

        let chosen = with_tracks(MASTER, Some("eng|Eng, dubbed"), Some("ita|Ita"));
        let lines: Vec<_> = chosen.lines().collect();
        assert_eq!(
            lines[1],
            r#"#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Eng, dubbed",LANGUAGE="eng",URI="eng?t=1",DEFAULT=YES,AUTOSELECT=YES"#
        );
        assert!(lines[2].ends_with("DEFAULT=NO,AUTOSELECT=NO"));
        assert_eq!(chosen.matches("TYPE=SUBTITLES").count(), 1);
        assert!(lines[3].contains(r#"URI="sub-ita""#));
        assert!(lines[4].ends_with(r#"AUDIO="a",SUBTITLES="s""#));
        assert_eq!(best_of(&chosen, &base(), 1080)[1], "https://a.example/v/eng?t=1");
    }

    #[test]
    fn changes_every_address() {
        let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,URI=\"audio?k=1\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhd/index?k=1\n\
                    #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x1\n#EXTINF:4,a=b\nhttps://cdn.example/1.ts\n";
        let mut seen = Vec::new();
        let changed = readdress(text, |address, nested| {
            seen.push((address.to_string(), nested));
            format!("<{address}>")
        });
        let expected = [
            ("audio?k=1", Target::Playlist),
            ("hd/index?k=1", Target::Playlist),
            ("key.bin", Target::Other),
            ("https://cdn.example/1.ts", Target::Piece),
        ];
        assert_eq!(seen, expected.map(|(address, target)| (address.to_string(), target)));
        assert!(changed.contains("#EXT-X-KEY:METHOD=AES-128,URI=\"<key.bin>\",IV=0x1\n#EXTINF:4,a=b\n<https://cdn.example/1.ts>\n"));
    }

    #[test]
    fn repackages_fragments() {
        let playlist = "#EXTM3U\n#EXT-X-MAP:URI=\"i.mp4\",BYTERANGE=\"9@0\"\n#EXTINF:6,\n#EXT-X-BYTERANGE:10@9\na.mp4\n#EXTINF:6,\n#EXT-X-BYTERANGE:5\na.mp4\n#EXTINF:6,\nb.gif\n";
        let name = |part: &Part| format!("{}[{}]", part.address, part.range.as_deref().unwrap_or(""));
        assert_eq!(
            repackaged(playlist, |start, piece| format!("{}+{}", name(start), name(piece))).unwrap(),
            "#EXTM3U\n#EXTINF:6,\ni.mp4[bytes=0-8]+a.mp4[bytes=9-18]\n#EXTINF:6,\ni.mp4[bytes=0-8]+a.mp4[bytes=19-23]\n#EXTINF:6,\ni.mp4[bytes=0-8]+b.gif[]\n"
        );
        assert!(is_fragmented(playlist));
        assert!(repackaged("#EXTM3U\n#EXTINF:6,\na.ts\n", |_, _| String::new()).is_none());
        assert!(
            repackaged(&playlist.replace("#EXT-X-MAP", "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXT-X-MAP"), |_, _| String::new()).is_none()
        );
    }

    #[test]
    fn recognizes_disguised_pieces() {
        assert!(is_disguised("/v/seg-1.WEBP") && is_disguised("a.png"));
        assert!(!is_disguised("/v.png/seg-1.ts") && !is_disguised("/v/seg-1") && !is_disguised("a.m4s"));
        assert_eq!(first_piece("#EXTM3U\n\n#EXTINF:6,\na.gif\nb.gif"), "a.gif");
    }
}
