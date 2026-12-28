//! Small things shared by the rest.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use std::{env, fmt, io, thread};

/// Why something did not work, in words for the log.
#[derive(Debug)]
pub struct Failure(pub String);

pub type Result<T> = std::result::Result<T, Failure>;

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure(error.to_string())
    }
}

pub fn fail<T>(reason: impl Into<String>) -> Result<T> {
    Err(Failure(reason.into()))
}

/// Firefox shows this in its Browser Console, Chrome in the terminal it was started from.
#[macro_export]
macro_rules! log {
    ($($part:tt)*) => { eprintln!($($part)*) };
}

/// Something that happens once, and that threads can wait for.
#[derive(Default)]
pub struct Flag(Mutex<bool>, Condvar);

impl Flag {
    pub fn raise(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }

    pub fn is_up(&self) -> bool {
        *self.0.lock().unwrap()
    }

    /// Waits up to a time, and tells whether it happened.
    pub fn wait(&self, time: Duration) -> bool {
        let guard = self.0.lock().unwrap();
        *self.1.wait_timeout_while(guard, time, |up| !*up).unwrap().0
    }
}

pub fn to_clock(total: u64) -> String {
    format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
}

pub fn from_clock(clock: &str) -> u64 {
    let parts: Vec<u64> = clock.split(':').map_while(|part| part.split('.').next()?.parse().ok()).collect();
    match parts[..] {
        [hours, minutes, seconds] => hours * 3600 + minutes * 60 + seconds,
        _ => 0,
    }
}

/// Browsers start programs with a short PATH on macOS, without the folders of package managers.
pub fn extend_path() {
    if cfg!(windows) {
        return;
    }
    let mut folders: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(Into::into));
    if let Some(home) = env::var_os("HOME") {
        folders.push(std::path::Path::new(&home).join(".local/bin"));
    }
    if let Ok(path) = env::join_paths(folders) {
        env::set_var("PATH", path);
    }
}

pub fn is_installed(program: &str) -> bool {
    let file = format!("{program}{}", env::consts::EXE_SUFFIX);
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|folder| folder.join(&file).is_file())
}

/// A program that runs unseen.
pub fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// What a program prints, unless it takes too long.
pub fn output_within(mut command: Command, limit: Duration) -> Result<Vec<u8>> {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut stdout = child.stdout.take().expect("piped");
    let reader = thread::spawn(move || {
        let mut data = Vec::new();
        stdout.read_to_end(&mut data).map(|_| data)
    });
    let begun = Instant::now();
    while child.try_wait()?.is_none() {
        if begun.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return fail("it took too long");
        }
        thread::sleep(Duration::from_millis(30));
    }
    Ok(reader.join().map_err(|_| Failure("unreadable output".into()))??)
}

pub fn escape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&#39;"),
            // Not allowed in XML, even escaped
            c if c < ' ' && !matches!(c, '\t' | '\n' | '\r') => {}
            c => result.push(c),
        }
    }
    result
}

fn unescape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        result.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest.find(';').map(|end| &rest[1..end]);
        let c = match entity {
            Some("amp") => Some('&'),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("quot") => Some('"'),
            Some("apos") => Some('\''),
            Some(code) => code
                .strip_prefix("#x")
                .map(|hex| u32::from_str_radix(hex, 16))
                .or_else(|| code.strip_prefix('#').map(str::parse))
                .and_then(|number| char::from_u32(number.ok()?)),
            None => None,
        };
        match c {
            Some(c) => {
                result.push(c);
                rest = &rest[entity.map_or(0, str::len) + 2..];
            }
            None => {
                result.push('&');
                rest = &rest[1..];
            }
        }
    }
    result + rest
}

/// Everything inside each element with a name, whatever its namespace.
pub fn xml_all<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let Some(end) = rest.find('>') else { break };
        let (tag, body) = (&rest[..end], &rest[end + 1..]);
        let full = tag.split([' ', '\t', '\r', '\n']).next().unwrap_or("");
        if full.rsplit(':').next() != Some(name) || full.starts_with('/') || tag.ends_with('/') {
            continue;
        }
        if let Some(close) = body.find(&format!("</{full}>")) {
            found.push(&body[..close]);
            rest = &body[close..];
        }
    }
    found
}

pub fn xml_text(xml: &str, name: &str) -> String {
    xml_all(xml, name).first().map(|text| unescape(text.trim())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_xml_with_any_prefix() {
        let xml = r#"<?xml version="1.0"?><s:a><u:Name x="1"> Tom &amp; &#39;J&#x65;rry&apos; &nope; </u:Name><b/><Name>2</Name></s:a>"#;
        assert_eq!(xml_text(xml, "Name"), "Tom & 'Jerry' &nope;");
        assert_eq!(xml_all(xml, "Name").len(), 2);
        assert_eq!(xml_text(xml, "Missing"), "");
        assert_eq!(xml_text("<a><Name>", "Name"), "");
    }

    #[test]
    fn converts_clocks() {
        assert_eq!(from_clock("1:01:29"), 3689);
        assert_eq!(from_clock("0:00:01.817"), 1);
        assert_eq!(from_clock("NOT_IMPLEMENTED"), 0);
        assert_eq!(to_clock(3689), "1:01:29");
    }
}
