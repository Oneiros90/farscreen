//! Subtitles that do not come with the video, written the way each kind of video wants them.

use serde_json::Value;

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
