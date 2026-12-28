//! Subtitles that do not come with the video, written the way each kind of video wants them.

use crate::util::{fail, Result};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use url::Url;

/// Times are in milliseconds. The text may have the tags `<i>`, `<b>` and `<u>`, and nothing else is a tag.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

/// The ticks of a second in MPEG-TS, whose clock starts again after 33 bits.
const TICKS: f64 = 90_000.0;
const CLOCK: u64 = 1 << 33;

/// How much of a file fits in one answer: browsers refuse those over 1 MB, and a byte may take six in JSON.
const PART: u64 = 128 * 1024;

/// The file that a path leads to, however it was copied: from a terminal, between quotes or as an address.
fn locate(path: &str) -> PathBuf {
    let path = path.trim();
    let path = ['"', '\''].iter().find_map(|quote| path.strip_prefix(*quote)?.strip_suffix(*quote)).unwrap_or(path);
    if let Some(file) = Url::parse(path).ok().filter(|url| url.scheme() == "file").and_then(|url| url.to_file_path().ok()) {
        return file;
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let full = |path: &str| match (path.strip_prefix("~/"), &home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    };
    let file = full(path);
    if cfg!(unix) && !file.exists() {
        full(&path.replace('\\', ""))
    } else {
        file
    }
}

/// A part of a subtitle file, each byte as a character. It is empty after the end.
pub fn read_part(path: &str, from: u64) -> Result<String> {
    let path = locate(path);
    // The extension has no business with other files.
    let is_known = path.extension().is_some_and(|end| end.eq_ignore_ascii_case("srt") || end.eq_ignore_ascii_case("vtt"));
    if !is_known || !path.is_absolute() || !path.is_file() {
        return fail("not a subtitle file");
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut data = Vec::new();
    file.take(PART).read_to_end(&mut data)?;
    Ok(data.into_iter().map(char::from).collect())
}

/// Reads a list of [start, end, text].
pub fn from_message(cues: &Value) -> Vec<Cue> {
    let read = |cue: &Value| Some(Cue { start: cue[0].as_u64()?, end: cue[1].as_u64()?, text: cue[2].as_str()?.to_string() });
    cues.as_array().into_iter().flatten().filter_map(read).collect()
}

fn clock(time: u64, point: char) -> String {
    format!("{:02}:{:02}:{:02}{point}{:03}", time / 3_600_000, time / 60_000 % 60, time / 1000 % 60, time % 1000)
}

pub fn srt(cues: &[Cue]) -> String {
    let write = |(at, cue): (usize, &Cue)| format!("{}\n{} --> {}\n{}\n\n", at + 1, clock(cue.start, ','), clock(cue.end, ','), cue.text);
    cues.iter().enumerate().map(write).collect()
}

/// WebVTT for a stream whose clock says `start`, in seconds, when its video begins.
pub fn vtt(cues: &[Cue], start: f64) -> String {
    let ticks = (start.max(0.0) * TICKS).round() as u64 % CLOCK;
    let mut result = format!("WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:{ticks}\n\n");
    for cue in cues {
        let mut text = cue.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        for tag in ["i", "b", "u", "/i", "/b", "/u"] {
            text = text.replace(&format!("&lt;{tag}&gt;"), &format!("<{tag}>"));
        }
        result.push_str(&format!("{} --> {}\n{text}\n\n", clock(cue.start, '.'), clock(cue.end, '.')));
    }
    result
}

/// The playlist of a track with all its subtitles in one file.
pub fn playlist(address: &str, cues: &[Cue], duration: u64) -> String {
    let last = cues.iter().map(|cue| cue.end.div_ceil(1000)).max().unwrap_or(0);
    let length = last.max(duration).max(1);
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{length}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n\
         #EXTINF:{length},\n{address}\n#EXT-X-ENDLIST\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_only_subtitle_files() {
        let folder = std::env::temp_dir().join(format!("farscreen test {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a b.SRT");
        std::fs::write(&file, [b'P', 0xe8]).unwrap();
        std::fs::write(folder.join("a.txt"), "x").unwrap();
        let path = file.to_str().unwrap();
        assert_eq!(read_part(path, 0).unwrap(), "P\u{e8}");
        assert_eq!(read_part(path, 1).unwrap(), "\u{e8}");
        assert_eq!(read_part(path, 2).unwrap(), "");
        assert!(read_part(&format!(" \"{path}\" "), 0).is_ok());
        assert!(read_part(Url::from_file_path(&file).unwrap().as_str(), 0).is_ok());
        #[cfg(unix)]
        assert!(read_part(&path.replace(' ', "\\ "), 0).is_ok());
        assert!(read_part(folder.join("a.txt").to_str().unwrap(), 0).is_err());
        assert!(read_part("a b.SRT", 0).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn writes_each_format() {
        let cues = from_message(&json!([[1500, 3_723_004, "<i>Tom & Jerry</i>\n1 < 2 --> x"], ["bad"]]));
        assert_eq!(srt(&cues), "1\n00:00:01,500 --> 01:02:03,004\n<i>Tom & Jerry</i>\n1 < 2 --> x\n\n");
        assert_eq!(
            vtt(&cues, 1.4),
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:126000\n\n\
             00:00:01.500 --> 01:02:03.004\n<i>Tom &amp; Jerry</i>\n1 &lt; 2 --&gt; x\n\n"
        );
        assert!(playlist("http://a/s.vtt", &cues, 60).contains("#EXTINF:3724,\nhttp://a/s.vtt\n"));
        assert!(playlist("http://a/s.vtt", &cues, 5000).contains("#EXT-X-TARGETDURATION:5000\n"));
    }
}
