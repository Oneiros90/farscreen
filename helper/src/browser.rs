//! Answers the extension. Each message is JSON after its length in four bytes.

use crate::device::{find, Device};
use crate::log;
use crate::session::{Job, Session};
use crate::util::{fail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Default)]
struct Host {
    devices: Mutex<HashMap<String, Device>>,
    session: Mutex<Option<Arc<Session>>>,
    /// Goes up with every request to play or stop, so that an older one can tell it is outdated.
    latest: AtomicU64,
    starting: Mutex<()>,
}

fn read_message(input: &mut impl Read) -> io::Result<Value> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let mut data = Vec::new();
    input.take(u32::from_ne_bytes(size).into()).read_to_end(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

fn write_message(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let data = message.to_string();
    output.write_all(&(data.len() as u32).to_ne_bytes())?;
    output.write_all(data.as_bytes())?;
    output.flush()
}

fn send(message: Value) {
    if let Err(error) = write_message(&mut io::stdout().lock(), &message) {
        log!("answering: {error}");
    }
}

/// Runs until the browser closes the connection.
pub fn run() {
    let host = Arc::new(Host::default());
    let mut input = io::stdin().lock();
    while let Ok(message) = read_message(&mut input) {
        let host = host.clone();
        thread::spawn(move || {
            let id = &message["id"];
            send(match host.answer(&message) {
                Ok(answer) => json!({ "id": id, "ok": true, "answer": answer }),
                Err(error) => {
                    log!("failed: {error}");
                    json!({ "id": id, "ok": false, "error": error.to_string() })
                }
            });
        });
    }
    let session = host.session.lock().unwrap().take();
    if let Some(session) = session {
        session.close();
    }
}

impl Host {
    fn session(&self) -> Result<Arc<Session>> {
        self.session.lock().unwrap().clone().map_or_else(|| fail("nothing is playing"), Ok)
    }

    fn answer(self: &Arc<Self>, message: &Value) -> Result<Value> {
        match message["type"].as_str() {
            Some("find") => {
                let host = self.clone();
                // The devices that the extension remembers may be on without announcing themselves.
                let known = message["known"].as_array().into_iter().flatten();
                let known = known.filter_map(|location| Some(location.as_str()?.to_string())).collect();
                find(known, move |device| {
                    send(json!({ "type": "device", "device": {
                        "id": device.id, "name": device.name, "model": device.model, "location": device.location,
                    } }));
                    host.devices.lock().unwrap().insert(device.id.clone(), device);
                });
            }
            Some("play") => self.play(message)?,
            Some("pause") => self.session()?.pause()?,
            Some("resume") => self.session()?.resume()?,
            Some("seek") => self.session()?.seek(message["position"].as_f64().unwrap_or(0.0) as u64)?,
            Some("status") => {
                let status = self.session()?.status()?;
                return Ok(json!({
                    "paused": status.is_paused, "position": status.position, "duration": status.duration, "canSeek": status.can_seek,
                }));
            }
            Some("stop") => {
                self.latest.fetch_add(1, Ordering::SeqCst);
                let session = self.session.lock().unwrap().take();
                if let Some(session) = session {
                    session.stop();
                }
            }
            _ => return fail("unknown request"),
        }
        Ok(Value::Null)
    }

    fn play(&self, message: &Value) -> Result<()> {
        let turn = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let mut job = Job::from_message(&message["video"]);
        let previous = self.session.lock().unwrap().take();
        if let Some(previous) = previous {
            if previous.job.url == job.url {
                job.at = previous.position(); // The same video with other tracks goes on from there
            }
            previous.close();
        }
        let _guard = self.starting.lock().unwrap();
        if turn != self.latest.load(Ordering::SeqCst) {
            return fail("cancelled");
        }
        let known = self.devices.lock().unwrap().get(message["device"]["id"].as_str().unwrap_or("")).cloned();
        let device = match known {
            Some(device) => device,
            // Remembered by the extension: ask it again, since it may have changed.
            None => Device::at(message["device"]["location"].as_str().unwrap_or(""))?,
        };
        let session = Session::new(device, job);
        *self.session.lock().unwrap() = Some(session.clone());
        session.start(|| send(json!({ "type": "ended" }))).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_trip() {
        let message = json!({ "id": 1, "text": "déjà vu ▶" });
        let mut data = Vec::new();
        write_message(&mut data, &message).unwrap();
        assert_eq!(read_message(&mut data.as_slice()).unwrap(), message);
        assert!(read_message(&mut &data[..3]).is_err());
    }
}
