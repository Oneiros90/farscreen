//! Puts this program where the browsers can find it.

use crate::util::{is_installed, Failure, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::{env, fs};

/// The name the extension calls.
const NAME: &str = "farscreen";
const FIREFOX_EXTENSION: &str = "farscreen@oneiros90.github.io";
const CHROME_EXTENSION: &str = "jkmmokkgcaolekggbbiplfbgnaebbiol";

/// Chrome and the browsers that work like it: their folder on macOS, on Linux, and their registry key on Windows.
const CHROMES: [(&str, &str, &str); 3] = [
    ("Google/Chrome", "google-chrome", r"Google\Chrome"),
    ("Chromium", "chromium", "Chromium"),
    ("Microsoft Edge", "microsoft-edge", r"Microsoft\Edge"),
];

/// A file that tells a browser about this program.
struct Manifest {
    path: PathBuf,
    /// Where Windows looks for the path of the file.
    keys: Vec<String>,
    /// Who may run this program.
    allowed: (&'static str, String),
}

fn home(name: &str) -> Result<PathBuf> {
    env::var_os(name).map(PathBuf::from).ok_or(Failure(format!("{name} is not set")))
}

fn folder() -> Result<PathBuf> {
    Ok(if cfg!(windows) {
        home("LOCALAPPDATA")?.join("Farscreen")
    } else if cfg!(target_os = "macos") {
        home("HOME")?.join("Library/Application Support/Farscreen")
    } else {
        home("HOME")?.join(".local/share/farscreen")
    })
}

fn manifests() -> Result<Vec<Manifest>> {
    let for_firefox = ("allowed_extensions", FIREFOX_EXTENSION.to_string());
    let for_chrome = ("allowed_origins", format!("chrome-extension://{CHROME_EXTENSION}/"));
    let key = |browser: &str| format!(r"HKCU\Software\{browser}\NativeMessagingHosts\{NAME}");
    if cfg!(windows) {
        let keys = CHROMES.iter().map(|(_, _, browser)| key(browser)).collect();
        return Ok(vec![
            Manifest { path: folder()?.join("firefox.json"), keys: vec![key("Mozilla")], allowed: for_firefox },
            Manifest { path: folder()?.join("chrome.json"), keys, allowed: for_chrome },
        ]);
    }
    let is_mac = cfg!(target_os = "macos");
    let home = home("HOME")?;
    let firefox =
        home.join(if is_mac { "Library/Application Support/Mozilla/NativeMessagingHosts" } else { ".mozilla/native-messaging-hosts" });
    let mut manifests = vec![Manifest { path: firefox, keys: vec![], allowed: for_firefox }];
    for (mac, linux, _) in CHROMES {
        let browser = if is_mac { home.join("Library/Application Support").join(mac) } else { home.join(".config").join(linux) };
        // The others are not on this computer.
        if browser.is_dir() {
            manifests.push(Manifest { path: browser.join("NativeMessagingHosts"), keys: vec![], allowed: for_chrome.clone() });
        }
    }
    for manifest in &mut manifests {
        manifest.path.push(format!("{NAME}.json"));
    }
    Ok(manifests)
}

fn describe(program: &Path, (field, extension): &(&str, String)) -> Value {
    let mut text = json!({
        "name": NAME, "description": "Plays videos on the devices of the local network", "path": program, "type": "stdio",
    });
    text[*field] = json!([extension]);
    text
}

/// A browser may be running the program that is there, so it is moved aside rather than overwritten.
fn replace(new: &Path, old: &Path) -> Result<()> {
    let aside = old.with_extension("old");
    let _ = fs::remove_file(&aside);
    if old.exists() {
        fs::rename(old, &aside)?;
    }
    fs::copy(new, old)?;
    let _ = fs::remove_file(&aside); // Windows refuses while it runs: the next installation does it
    Ok(())
}

pub fn install() -> Result<()> {
    let folder = folder()?;
    let program = folder.join(format!("{NAME}{}", env::consts::EXE_SUFFIX));
    let here = env::current_exe()?;
    fs::create_dir_all(&folder)?;
    if here.canonicalize()? != program.canonicalize().unwrap_or_default() {
        replace(&here, &program)?;
    }
    for Manifest { path, keys, allowed } in manifests()? {
        fs::create_dir_all(path.parent().expect("it is in a folder"))?;
        fs::write(&path, format!("{:#}\n", describe(&program, &allowed)))?;
        for key in keys {
            registry(&["add", &key, "/ve", "/t", "REG_SZ", "/f", "/d", &path.to_string_lossy()])?;
        }
    }
    println!("Farscreen is installed. Your browser can use it right away.");
    for tool in ["yt-dlp", "ffmpeg"] {
        if !is_installed(tool) {
            println!("Optional: install {tool} to play more videos.");
        }
    }
    Ok(())
}

pub fn uninstall() -> Result<()> {
    for Manifest { path, keys, .. } in manifests()? {
        for key in keys {
            let _ = registry(&["delete", &key, "/f"]);
        }
        let _ = fs::remove_file(path);
    }
    let folder = folder()?;
    if folder.exists() {
        // Windows cannot delete a running program, so running the copy installed there leaves it behind.
        fs::remove_dir_all(&folder).map_err(|error| Failure(format!("{} is still there: {error}", folder.display())))?;
    }
    println!("Farscreen is removed.");
    Ok(())
}

/// Changes the registry of Windows, where the browsers look for the manifests.
fn registry(arguments: &[&str]) -> Result<()> {
    use std::process::Stdio;
    let status = crate::util::command("reg").args(arguments).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if status.success() {
        Ok(())
    } else {
        crate::util::fail("the registry could not be changed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_browser_gets_its_own_manifest() {
        let firefox = describe(Path::new("/a/farscreen"), &("allowed_extensions", FIREFOX_EXTENSION.into()));
        assert_eq!((firefox["path"].as_str(), firefox["allowed_extensions"][0].as_str()), (Some("/a/farscreen"), Some(FIREFOX_EXTENSION)));
        assert!(firefox.get("allowed_origins").is_none());
        assert!(manifests().unwrap().iter().all(|manifest| manifest.path.extension().is_some_and(|end| end == "json")));
    }
}
