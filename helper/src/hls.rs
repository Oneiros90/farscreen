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

/// The playlist with every address changed by `change(address, is it a playlist)`.
pub fn readdress(playlist: &str, mut change: impl FnMut(&str, bool) -> String) -> String {
    let mut result = String::new();
    let mut nested = false;
    for line in playlist.lines().map(str::trim) {
        if line.starts_with('#') {
            let of_playlist = line.starts_with("#EXT-X-MEDIA:") || line.starts_with("#EXT-X-I-FRAME-STREAM-INF:");
            let address = attribute(line, "URI");
            if address.is_empty() {
                result.push_str(line);
            } else {
                let changed = format!("\"{}\"", change(address, of_playlist));
                let mut list = attributes(line);
                for (name, value) in &mut list {
                    if *name == "URI" {
                        *value = &changed;
                    }
                }
                result.push_str(&with_attributes(line, &list));
            }
            nested |= line.starts_with("#EXT-X-STREAM-INF:");
        } else if !line.is_empty() {
            result.push_str(&change(line, nested));
            nested = false;
        }
        result.push('\n');
    }
    result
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
        Url::parse("https://a.it/v/m").unwrap()
    }

    #[test]
    fn converts_the_best_picture_with_its_sound() {
        assert_eq!(best_of(MASTER, &base(), 1080), ["https://a.it/v/hd?t=1", "https://a.it/v/ita?t=1"]);
        assert_eq!(best_of(MASTER, &base(), 480), ["https://a.it/v/low?t=1", "https://a.it/v/ita?t=1"]);
        assert_eq!(best_of("#EXTM3U\n#EXTINF:4,\n1.ts\n", &base(), 1080), ["https://a.it/v/m"]);
    }

    #[test]
    fn keeps_only_the_chosen_tracks() {
        let plain = with_tracks(MASTER, None, None);
        assert!(!plain.contains("SUBTITLES"));
        assert!(plain.contains(r#"CODECS="avc1.64001f,mp4a.40.2",RESOLUTION=1280x720"#));

        let chosen = with_tracks(MASTER, Some("eng|Eng, dubbed"), Some("ita|Ita"));
        let lines: Vec<_> = chosen.lines().collect();
        assert_eq!(lines[1], r#"#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Eng, dubbed",LANGUAGE="eng",URI="eng?t=1",DEFAULT=YES,AUTOSELECT=YES"#);
        assert!(lines[2].ends_with("DEFAULT=NO,AUTOSELECT=NO"));
        assert_eq!(chosen.matches("TYPE=SUBTITLES").count(), 1);
        assert!(lines[3].contains(r#"URI="sub-ita""#));
        assert!(lines[4].ends_with(r#"AUDIO="a",SUBTITLES="s""#));
        assert_eq!(best_of(&chosen, &base(), 1080)[1], "https://a.it/v/eng?t=1");
    }

    #[test]
    fn changes_every_address() {
        let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,URI=\"audio?k=1\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhd/index?k=1\n\
                    #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x1\n#EXTINF:4,a=b\nhttps://cdn.it/1.ts\n";
        let mut seen = Vec::new();
        let changed = readdress(text, |address, nested| {
            seen.push((address.to_string(), nested));
            format!("<{address}>")
        });
        let expected = [("audio?k=1", true), ("hd/index?k=1", true), ("key.bin", false), ("https://cdn.it/1.ts", false)];
        assert_eq!(seen, expected.map(|(address, nested)| (address.to_string(), nested)));
        assert!(changed.contains("#EXT-X-KEY:METHOD=AES-128,URI=\"<key.bin>\",IV=0x1\n#EXTINF:4,a=b\n<https://cdn.it/1.ts>\n"));
    }
}
