//! Asks yt-dlp for the video behind a page, and picks the formats that suit most devices.

use crate::util::{command, fail, is_installed, output_within, Failure, Result};
use crate::web::Headers;
use serde_json::Value;
use std::cmp::Ordering;
use std::time::Duration;

pub fn resolve(url: &str) -> Result<Value> {
    if !is_installed("yt-dlp") {
        return fail("this site needs yt-dlp");
    }
    let mut program = command("yt-dlp");
    program.args(["--ignore-config", "--no-playlist", "--no-warnings", "-J", "--", url]);
    let output = output_within(program, Duration::from_secs(90))?;
    let mut info: Value = serde_json::from_slice(&output).map_err(|_| Failure("yt-dlp found no video on this page".into()))?;
    if let Some(first) = info["entries"].get_mut(0) {
        info = first.take();
    }
    if info["formats"].as_array().is_none_or(Vec::is_empty) {
        return fail("yt-dlp found no video on this page");
    }
    Ok(info)
}

pub fn is_hls(format: &Value) -> bool {
    format["protocol"].as_str().is_some_and(|protocol| protocol.starts_with("m3u8"))
}

pub fn headers_of(format: &Value) -> Headers {
    let list = format["http_headers"].as_object().into_iter().flatten();
    // A compressed answer could not be passed on as it is.
    list.filter(|(name, _)| !name.eq_ignore_ascii_case("accept-encoding"))
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
        .collect()
}

fn codec<'a>(format: &'a Value, kind: &str) -> Option<&'a str> {
    format[kind].as_str()
}

/// H.264 first, then the tallest picture.
fn quality(format: &Value) -> (bool, u64) {
    let picture = codec(format, "vcodec").unwrap_or("");
    let is_common = picture.is_empty() || picture.starts_with("avc") || picture.starts_with("h264");
    (is_common, format["height"].as_u64().unwrap_or(0))
}

fn number(format: &Value, name: &str) -> f64 {
    format[name].as_f64().unwrap_or(0.0)
}

fn best<'a>(formats: impl Iterator<Item = &'a Value>, compare: impl Fn(&Value, &Value) -> Ordering) -> Option<&'a Value> {
    formats.reduce(|best, other| if compare(other, best).is_gt() { other } else { best })
}

/// A format with sound, and a separate picture and sound when they are better.
pub fn pick(info: &Value, max_height: u64) -> (Option<&Value>, Option<(&Value, &Value)>) {
    let formats: Vec<&Value> = info["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| matches!(f["protocol"].as_str(), Some("http" | "https" | "m3u8" | "m3u8_native")) && f["has_drm"] != true)
        .filter(|f| f["height"].as_u64().unwrap_or(0) <= max_height)
        .collect();
    let all = || formats.iter().copied();
    let has = |f: &Value, kind: &str| codec(f, kind).is_some_and(|name| name != "none");
    let lacks = |f: &Value, kind: &str| codec(f, kind) == Some("none");
    let by_picture = |a: &Value, b: &Value| {
        quality(a).cmp(&quality(b)).then(is_hls(b).cmp(&is_hls(a))).then(number(a, "tbr").total_cmp(&number(b, "tbr")))
    };
    // The original language first, then what plays without converting.
    let by_sound = |a: &Value, b: &Value| {
        let key = |f: &Value| {
            let is_aac = codec(f, "acodec").unwrap_or("").starts_with("mp4a");
            (f["language_preference"].as_i64().unwrap_or(0), is_aac, f["audio_channels"].as_u64().unwrap_or(2) <= 2)
        };
        key(a).cmp(&key(b)).then(number(a, "abr").total_cmp(&number(b, "abr")))
    };
    let whole = best(all().filter(|f| !lacks(f, "vcodec") && !lacks(f, "acodec")), by_picture);
    let picture = best(all().filter(|f| has(f, "vcodec") && lacks(f, "acodec")), by_picture);
    let sound = best(all().filter(|f| lacks(f, "vcodec") && has(f, "acodec")), by_sound);
    let pair = picture.zip(sound).filter(|(picture, _)| whole.is_none_or(|whole| quality(whole) < quality(picture)));
    (whole, pair)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_what_devices_play() {
        let f = |id: &str, height: Option<u64>, picture: &str, sound: &str, abr: u64, channels: u64| json!({ "format_id": id, "height": height, "vcodec": picture, "acodec": sound, "protocol": "https", "abr": abr, "audio_channels": channels });
        let both = f("both", Some(360), "avc1", "mp4a", 0, 2);
        let info = json!({ "formats": [both, f("4k", Some(2160), "avc1", "none", 0, 0), f("av1", Some(1080), "av01", "none", 0, 0),
            f("hd", Some(1080), "avc1", "none", 0, 0), f("opus", None, "none", "opus", 160, 2),
            f("5.1", None, "none", "mp4a", 380, 6), f("aac", None, "none", "mp4a", 128, 2)] });
        let (whole, pair) = pick(&info, 1080);
        let (picture, sound) = pair.unwrap();
        assert_eq!(
            (&whole.unwrap()["format_id"], &picture["format_id"], &sound["format_id"]),
            (&json!("both"), &json!("hd"), &json!("aac"))
        );
        assert!(pick(&json!({ "formats": [both] }), 1080).1.is_none());
        assert!(pick(&json!({}), 1080).0.is_none());
    }
}
