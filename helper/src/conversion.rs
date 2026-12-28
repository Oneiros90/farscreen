//! ffmpeg repackaging a video for the device, through a temporary file that disappears at the end.

use crate::log;
use crate::server::{Request, STREAMED, TS_MIME};
use crate::util::{command, fail, output_within, Result};
use crate::web::{Headers, USER_AGENT};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use std::{env, io, process, thread};

const CHUNK: usize = 256 * 1024;
/// How far a conversion may run ahead of the device.
const MAX_AHEAD: u64 = 1024 * 1024 * 1024;
const PROTOCOLS: &str = "http,https,tcp,tls,crypto,data,httpproxy";
/// What fits in the package made here.
const PICTURES: [&str; 3] = ["h264", "hevc", "mpeg2video"];
const SOUNDS: [&str; 4] = ["aac", "ac3", "eac3", "mp3"];

/// The formats of a video, empty when they cannot be told.
#[derive(Default, Clone)]
pub struct Codecs {
    pub picture: String,
    pub sound: String,
}

fn header_lines(headers: &Headers) -> String {
    headers
        .iter()
        .filter(|(name, _)| !name.eq_ignore_ascii_case("user-agent"))
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect()
}

fn user_agent(headers: &Headers) -> &str {
    headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("user-agent")).map_or(USER_AGENT, |(_, value)| value)
}

pub fn probe(url: &str, headers: &Headers) -> Codecs {
    let mut program = command("ffprobe");
    program.args(["-v", "error", "-protocol_whitelist", PROTOCOLS, "-user_agent", user_agent(headers)]);
    program.args(["-headers", &header_lines(headers), "-show_entries", "stream=codec_type,codec_name", "-of", "json", url]);
    let answer = output_within(program, Duration::from_secs(20)).ok().and_then(|data| serde_json::from_slice::<Value>(&data).ok());
    let first = |kind: &str| {
        let streams = answer.as_ref()?["streams"].as_array()?;
        Some(streams.iter().find(|stream| stream["codec_type"] == kind)?["codec_name"].as_str()?.to_string())
    };
    Codecs { picture: first("video").unwrap_or_default(), sound: first("audio").unwrap_or_default() }
}

/// What the clock of a stream says at its beginning, in seconds: 0 when it cannot be told.
pub fn start_of(url: &str) -> f64 {
    let mut program = command("ffprobe");
    program.args(["-v", "error", "-protocol_whitelist", PROTOCOLS, "-show_entries", "format=start_time", "-of", "json", url]);
    let answer = output_within(program, Duration::from_secs(20)).ok().and_then(|data| serde_json::from_slice::<Value>(&data).ok());
    answer.and_then(|answer| answer["format"]["start_time"].as_str()?.parse().ok()).unwrap_or(0.0)
}

/// Turns a fragment of an MP4 into MPEG-TS, keeping its place in time.
pub fn repackage(start: &[u8], piece: &[u8]) -> Result<Vec<u8>> {
    let mut program = command("ffmpeg");
    program.args(["-hide_banner", "-loglevel", "error", "-f", "mp4", "-i", "pipe:0", "-map", "0:v:0?", "-map", "0:a:0?", "-c", "copy"]);
    program.args(["-copyts", "-muxdelay", "0", "-muxpreload", "0", "-f", "mpegts", "pipe:1"]);
    let mut child = program.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let mut input = child.stdin.take().expect("piped");
    let mut output = child.stdout.take().expect("piped");
    let mut result = Vec::with_capacity(piece.len() + piece.len() / 16);
    thread::scope(|scope| {
        scope.spawn(move || {
            // If ffmpeg gives up, its status tells.
            let _ = input.write_all(start).and_then(|()| input.write_all(piece));
        });
        output.read_to_end(&mut result)
    })?;
    if child.wait()?.success() && !result.is_empty() {
        Ok(result)
    } else {
        fail("a piece could not be repackaged")
    }
}

pub struct Conversion {
    file: File,
    child: Mutex<Child>,
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default)]
struct Progress {
    size: u64,
    sent: u64,
    done: bool,
}

/// A file that the system deletes when it is closed, even if this program is killed.
fn temporary_file() -> io::Result<File> {
    let mut number = [0u8; 8];
    getrandom::fill(&mut number).map_err(|error| io::Error::other(error.to_string()))?;
    let path = env::temp_dir().join(format!("farscreen-{}-{:x}", process::id(), u64::from_ne_bytes(number)));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0400_0000); // FILE_FLAG_DELETE_ON_CLOSE
        options.open(path)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = options.mode(0o600).open(&path)?;
        std::fs::remove_file(path)?;
        Ok(file)
    }
}

#[cfg(unix)]
fn write_at(file: &File, data: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, data, at)
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, at)
}

#[cfg(windows)]
fn write_at(file: &File, mut data: &[u8], mut at: u64) -> io::Result<()> {
    while !data.is_empty() {
        let size = std::os::windows::fs::FileExt::seek_write(file, data, at)?;
        data = &data[size..];
        at += size as u64;
    }
    Ok(())
}

#[cfg(windows)]
fn read_at(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, at)
}

impl Conversion {
    /// Joins one or two addresses: a whole video, or a picture and its sound.
    pub fn start(inputs: &[String], headers: &Headers, codecs: &Codecs, max_height: u64) -> Result<Arc<Conversion>> {
        let mut program = command("ffmpeg");
        program.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
        for url in inputs {
            program.args(["-protocol_whitelist", PROTOCOLS, "-user_agent", user_agent(headers), "-headers", &header_lines(headers)]);
            program.args(["-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_on_network_error", "1", "-reconnect_delay_max", "10"]);
            if url.ends_with(".m3u8") {
                program.args(["-http_persistent", "0"]); // ffmpeg often trips over the connections it keeps
            }
            program.args(["-i", url]);
        }
        program.args(["-map", "0:v:0", "-map", &format!("{}:a:0?", inputs.len() - 1)]);
        if PICTURES.contains(&codecs.picture.as_str()) {
            program.args(["-c:v", "copy"]);
        } else {
            let encoder: &[&str] = if cfg!(target_os = "macos") { &["h264_videotoolbox"] } else { &["libx264", "-preset", "veryfast"] };
            program.arg("-c:v").args(encoder).args([
                "-b:v",
                "8M",
                "-pix_fmt",
                "yuv420p",
                "-vf",
                &format!("scale=-2:'min({max_height},ih)'"),
            ]);
        }
        if SOUNDS.contains(&codecs.sound.as_str()) {
            program.args(["-c:a", "copy"]);
        } else {
            program.args(["-c:a", "aac", "-b:a", "192k", "-ac", "2"]);
        }
        program.args(["-f", "mpegts", "pipe:1"]);

        let file = temporary_file()?;
        let mut child = program.stdout(Stdio::piped()).spawn()?;
        let output = child.stdout.take().expect("piped");
        let conversion = Arc::new(Conversion { file, child: Mutex::new(child), progress: Mutex::default(), changed: Condvar::new() });
        let worker = conversion.clone();
        thread::spawn(move || {
            if let Err(error) = worker.fill(output) {
                log!("converting: {error}");
            }
            worker.stop();
        });
        Ok(conversion)
    }

    fn fill(&self, mut output: ChildStdout) -> io::Result<()> {
        let mut buffer = vec![0; CHUNK];
        loop {
            let progress = self.progress.lock().unwrap();
            let progress = self.changed.wait_while(progress, |p| !p.done && p.size - p.sent > MAX_AHEAD).unwrap();
            let (done, at) = (progress.done, progress.size);
            drop(progress);
            let size = if done { 0 } else { output.read(&mut buffer)? };
            if size == 0 {
                return Ok(());
            }
            write_at(&self.file, &buffer[..size], at)?;
            self.progress.lock().unwrap().size += size as u64;
            self.changed.notify_all();
        }
    }

    pub fn serve(&self, request: &mut Request) -> Result<()> {
        let mut at = request.first_byte();
        let range = if at > 0 { format!("bytes {at}-/*") } else { String::new() };
        request.close_after(); // Its length is not known
        request.reply(
            if at > 0 { 206 } else { 200 },
            &[
                ("Content-Type", TS_MIME),
                ("Content-Range", &range),
                ("contentFeatures.dlna.org", STREAMED),
                ("transferMode.dlna.org", "Streaming"),
            ],
        )?;
        let mut buffer = vec![0; CHUNK];
        while request.wants_body() {
            let progress = self.progress.lock().unwrap();
            let progress = self.changed.wait_while(progress, |p| !p.done && p.size <= at).unwrap();
            let available = progress.size.saturating_sub(at);
            drop(progress);
            if available == 0 {
                break;
            }
            let limit = CHUNK.min(usize::try_from(available).unwrap_or(CHUNK));
            let size = read_at(&self.file, &mut buffer[..limit], at)?;
            request.send(&buffer[..size])?;
            at += size as u64;
            let mut progress = self.progress.lock().unwrap();
            progress.sent = progress.sent.max(at);
            drop(progress);
            self.changed.notify_all();
        }
        Ok(())
    }

    /// Ends the conversion. What is already converted can still be served.
    pub fn stop(&self) {
        self.progress.lock().unwrap().done = true;
        self.changed.notify_all();
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temporary_file_can_be_read_while_written() {
        let file = temporary_file().unwrap();
        write_at(&file, b"hello", 0).unwrap();
        write_at(&file, b"world", 5).unwrap();
        let mut buffer = [0; 5];
        assert_eq!(read_at(&file, &mut buffer, 3).unwrap(), 5);
        assert_eq!(&buffer, b"lowor");
    }

    #[test]
    fn the_user_agent_has_its_own_option() {
        let headers = vec![("User-Agent".to_string(), "A".to_string()), ("Referer".to_string(), "https://a.example/".to_string())];
        assert_eq!((user_agent(&headers), header_lines(&headers).as_str()), ("A", "Referer: https://a.example/\r\n"));
        assert_eq!(user_agent(&vec![]), USER_AGENT);
    }
}
