//! Finds the devices on the local network that play video over DLNA, and plays videos on them.
//! Firefox and Chrome run this program for the Farscreen extension. In a terminal it also works on its own.

mod browser;
mod captions;
mod conversion;
mod device;
mod hls;
mod install;
mod server;
mod session;
mod site;
mod util;
mod web;

use session::{Job, Session};
use std::process::exit;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, io};
use util::{fail, to_clock, Flag, Result};

const USAGE: &str = "\
farscreen install                  let the browsers use this program
farscreen uninstall
farscreen find                     list the devices
farscreen play DEVICE URL [KIND]   KIND is hls, dash, file or page";

fn main() {
    util::extend_path();
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        // Firefox names its manifest and the extension. Chrome names the extension, and on Windows its window.
        [caller, ..] if caller.ends_with(".json") || caller.starts_with("chrome-extension://") => {
            browser::run();
            Ok(())
        }
        ["install"] => install::install(),
        ["uninstall"] => install::uninstall(),
        ["find"] => {
            device::find(vec![], |device| println!("{}  ({}, {})", device.name, device.model, device.host));
            Ok(())
        }
        ["play", device, url] => play(device, url, "page"),
        ["play", device, url, kind] => play(device, url, kind),
        // Someone double-clicked it.
        [] if cfg!(windows) => {
            let result = install::install();
            if let Err(error) = &result {
                eprintln!("{error}");
            }
            println!("Press Enter to close.");
            let _ = io::stdin().read_line(&mut String::new());
            result
        }
        _ => fail(USAGE),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        exit(1);
    }
}

fn play(name: &str, url: &str, kind: &str) -> Result<()> {
    let found = Arc::new(Mutex::new(None));
    let (wanted, result) = (name.to_lowercase(), found.clone());
    device::find(vec![], move |device| {
        if device.name.to_lowercase().contains(&wanted) {
            result.lock().unwrap().get_or_insert(device);
        }
    });
    let Some(device) = found.lock().unwrap().take() else { return fail("device not found") };
    let ended = Arc::new(Flag::default());
    let session = Session::new(device.clone(), Job { url: url.into(), kind: kind.into(), ..Job::default() });
    let on_end = ended.clone();
    session.start(move || on_end.raise())?;
    while !ended.wait(Duration::from_secs(5)) {
        if let (Ok(state), Ok((position, length))) = (device.state(), device.position()) {
            println!("{} {} of {}", state.name, to_clock(position), to_clock(length));
        }
    }
    Ok(())
}
