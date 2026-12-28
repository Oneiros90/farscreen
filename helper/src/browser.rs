//! Answers the extension. Each message is JSON after its length in four bytes.

use crate::captions::read_part;
use crate::device::{find, Device};
use crate::log;
use crate::session::{Job, Session, Status};
use crate::util::{fail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

#[derive(Default)]
struct Host {
    devices: Mutex<HashMap<String, Device>>,
    /// One for each device in use.
    sessions: Mutex<Vec<Arc<Session>>>,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
}

/// The requests to play on one device.
#[derive(Default)]
struct Turn {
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
    let sessions = std::mem::take(&mut *host.sessions.lock().unwrap());
    for session in sessions {
        session.close();
    }
}

impl Host {
    fn sessions(&self) -> MutexGuard<'_, Vec<Arc<Session>>> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|session| !session.is_over());
        sessions
    }

    fn turn(&self, id: &str) -> Arc<Turn> {
        self.turns.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    fn device(&self, id: &str, location: &str) -> Result<Device> {
        if let Some(device) = self.devices.lock().unwrap().get(id) {
            return Ok(device.clone());
        }
        // Remembered by the extension: ask it again, since it may have changed.
        let device = Device::at(location)?;
        self.devices.lock().unwrap().insert(id.to_string(), device.clone());
        Ok(device)
    }

    fn answer(self: &Arc<Self>, message: &Value) -> Result<Value> {
        let text = |name: &str| message["device"][name].as_str().unwrap_or("");
        let (id, location) = (text("id"), text("location"));
        let session = || self.sessions().iter().find(|session| session.is_on(id, location)).cloned();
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
            Some("read") => {
                let from = message["from"].as_u64().unwrap_or(0);
                return Ok(read_part(message["path"].as_str().unwrap_or(""), from)?.into());
            }
            Some("play") => self.play(id, location, &message["video"])?,
            Some("pause") => drop(self.device(id, location)?.pause()?),
            Some("resume") => drop(self.device(id, location)?.resume()?),
            Some("seek") => {
                if session().is_some_and(|session| !session.can_seek()) {
                    return fail("this video cannot be moved");
                }
                self.device(id, location)?.seek(message["position"].as_f64().unwrap_or(0.0) as u64)?;
            }
            Some("status") => {
                let status = match session() {
                    Some(session) => session.status()?,
                    None => {
                        let device = self.device(id, location)?;
                        let status = Status::of(&device)?;
                        Status { title: if status.state == "idle" { String::new() } else { device.title() }, ..status }
                    }
                };
                return Ok(json!({
                    "state": status.state, "position": status.position, "duration": status.duration, "canSeek": status.can_seek,
                    "title": status.title,
                }));
            }
            Some("stop") => {
                self.turn(id).latest.fetch_add(1, Ordering::SeqCst);
                match session() {
                    Some(session) => session.stop(),
                    None => self.device(id, location)?.stop(),
                }
            }
            _ => return fail("unknown request"),
        }
        Ok(Value::Null)
    }

    fn play(&self, id: &str, location: &str, video: &Value) -> Result<()> {
        let turn = self.turn(id);
        let mine = turn.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let mut job = Job::from_message(video);
        let previous = self.sessions().iter().find(|session| session.is_on(id, location)).cloned();
        if let Some(previous) = previous {
            if previous.job.url == job.url {
                job.at = previous.position(); // The same video with other tracks goes on from there
            }
            previous.close();
        }
        let _guard = turn.starting.lock().unwrap();
        if mine != turn.latest.load(Ordering::SeqCst) {
            return fail("cancelled");
        }
        let session = Session::new(self.device(id, location)?, job);
        self.sessions().push(session.clone());
        let device = json!({ "id": id, "location": location });
        session.start(move || send(json!({ "type": "ended", "device": device }))).map(|_| ())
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
