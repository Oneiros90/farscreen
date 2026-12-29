# <img src="docs/icon.svg" width="28" alt=""> Farscreen

An extension for Firefox and Chrome that finds the video on the current page and plays it on another screen, without leaving the browser.

When a page has a video, or a device is playing one, a small icon appears in the address bar of Firefox, or turns blue in the toolbar of Chrome.
Click it, choose the device, then the video, and *Apply*.

Chrome hides the icons of new extensions. To see it, click the puzzle piece in the toolbar, then the pin next to Farscreen.
It is grey, and turns blue when a page has a video or a device is playing one.

![The icon in the address bar of Firefox](docs/address-bar.png)

- **Another video, audio or subtitles?** Click the name of the video at any time, change what you want, and *Apply*.
- **Subtitles of your own?** Under *Subtitles*, choose *Add subtitles* and pick an SRT or VTT file. If they come too soon or too late,
  change the delay.
- **Want to keep the subtitles?** The button next to them downloads them as an SRT file. It is there only when they can be: they
  are yours, or a whole WebVTT track of an HLS stream, not live or encrypted.
- **Several devices?** Each one plays its own video. Choose another to see what it is doing, even if it was not Farscreen to start it.
- **It didn't play?** Click the name of the video to try another source for it, such as the page itself.
- **Want to pause, jump or stop?** While a video plays on a device, the icon is there on every site, with the controls.
  Firefox hides it on empty tabs.
  Volume is on the device's own remote. Live streams, and videos that have to be converted, can pause but not jump.

## Requirements

- Firefox 142 or later, or Chrome 126 or later. Chromium and Edge should work like Chrome.
- A device that plays video over DLNA, on the same network: many smart TVs, and some set-top boxes, projectors and media centers.
  Apple TV and Chromecast do not use DLNA and are not supported.
- The helper, a small program that finds the devices and serves them the videos, because an extension cannot.
- Optional: [yt-dlp](https://github.com/yt-dlp/yt-dlp) for YouTube and other video sites, and [ffmpeg](https://ffmpeg.org/)
  for videos the device cannot play as they are. YouTube needs both, and [Deno](https://deno.com/).

Farscreen is young, and devices differ a lot. If something does not work on yours, please open an issue with its model and your system.

### Installing the extension

It is not in the stores yet. Until then, [run it from the source](#development).

### Installing the helper

The same helper serves every browser. It installs itself for the current user, without administrator rights, and the
extension shows how when it is missing. To update it, install it again.

**macOS and Linux**, in the terminal:

```bash
curl -fsSLo /tmp/farscreen https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen-$(uname -s)-$(uname -m) && chmod +x /tmp/farscreen && /tmp/farscreen install
```

**Windows**, in the terminal:

```powershell
powershell -c "cd ([IO.Path]::GetTempPath()); irm https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen-Windows-x86_64.exe -OutFile farscreen.exe; .\farscreen.exe install"
```

Or download [the same file](https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen-Windows-x86_64.exe) and open it.
It is not signed, so Windows may ask for confirmation.

It copies itself here, and tells each browser it finds where it is:

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/Farscreen` |
| Linux | `~/.local/share/farscreen` |
| Windows | `%LOCALAPPDATA%\Farscreen` |

- If you add another browser later, install the helper again.
- If the system asks, allow the browser to find devices on the local network, and Farscreen to receive connections: that is
  how the device gets the video. A firewall on Linux has to let the device in too.
- On Linux, browsers installed from Snap or Flatpak may not be able to start the helper.

The browser starts the helper when you open the icon, and closes it when the browser quits.

### Uninstalling the helper

Quit the browsers first, since they may be running it. Then, in the terminal:

**macOS**

```bash
"$HOME/Library/Application Support/Farscreen/farscreen" uninstall
```

**Linux**

```bash
~/.local/share/farscreen/farscreen uninstall
```

**Windows**, where a program cannot delete itself, so this downloads another copy to do it:

```powershell
powershell -c "cd ([IO.Path]::GetTempPath()); irm https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen-Windows-x86_64.exe -OutFile farscreen.exe; .\farscreen.exe uninstall"
```

It deletes its folder, and what told the browsers where it was. The extension stays: remove it from the browser. If you installed
yt-dlp and ffmpeg only for Farscreen, remove them the way you installed them.

## How a video gets to the device

The helper tries the lightest way first, and moves on until the device reports that the video is moving:

| Way | When | The computer must stay on | Seeking |
| --- | --- | --- | --- |
| Direct | HLS streams with a single audio track and no subtitles, not even added ones | No | Yes |
| Arranged | HLS streams with tracks to choose from | Yes | Yes |
| Repackaged | HLS streams made of MP4 fragments, when the device refuses them as they are. `ffmpeg` changes only the container, piece by piece | Yes | Yes |
| Relayed | Video files, and streams that check which site asks for them | Yes | Yes |
| Converted | Everything else, repackaged by `ffmpeg` | Yes | No |

Some sites give the pieces of their streams false names, such as `.png`. The helper gives them their true ones back,
because devices go by the name.

YouTube is always converted: its picture and sound come separately. It goes up to 1080p. A conversion uses a temporary
file as large as the video, which disappears at the end. If the site or the device drops a video half way, the helper
tries to resume it, except that a device which drops a converted video has to be started again.

The device gets one subtitle track at a time, because some TVs hang on two. When you change track, the video starts again
from where it was. Videos that have to be converted lose their subtitles.

Subtitles that you add become a track of an HLS stream, which then goes through the computer. With a video file they are
only offered to the device, in the ways of Samsung and of others, because DLNA has no standard for them: some devices ignore them.

It does not work with DRM-protected video (Netflix, Disney+, Prime Video and similar), with sites that need your login
(cookies are never read), or in private windows.

## Privacy

Nothing is sent until you choose a video for a device. Then the address of the video, the title of the page and the name of the site
go to the helper on your computer, which contacts only that site and your device. There are no analytics.
The extension remembers the devices it found and the languages you chose. While the helper serves a video, only the
chosen device can fetch it. Subtitles are read from the file you choose. The [privacy policy](PRIVACY.md) has the details.

| Permission | Why |
| --- | --- |
| Access your data for all websites | Videos can be on any site |
| Access browser activity during navigation | To forget a page's videos when you leave it |
| Exchange messages with other programs | To talk to the helper |

## Development

```bash
npm ci
npm start              # Firefox with the extension loaded
npm run start:chrome   # the same with Chrome
npm test
npm run lint
npm run build          # dist/farscreen-firefox-<version>.zip and dist/farscreen-chrome-<version>.zip
```

The extension is in `extension/`, ready for Firefox. The version for Chrome is the same folder with the few files of
`chrome/` over it, put together in `dist/chrome`. If your Chrome does not load it from the command line, open
`chrome://extensions`, turn on developer mode and load that folder.

```bash
cd helper
cargo run -- install   # build the helper and let the browsers use it
cargo test
cargo fmt
```

| File | Role |
| --- | --- |
| `extension/detect.js` | Decides which videos a page offers (pure functions, unit tested) |
| `extension/captions.js` | Reads and writes subtitle files (pure functions, unit tested) |
| `extension/content.js` | Reports `<video>` elements, including those in shadow DOM |
| `extension/background.js` | Watches for stream playlists, shows the icon, talks to the helper |
| `extension/choose.html` | What the icon opens |
| `extension/platform.js`, `chrome/platform.js` | What each browser does in its own way |
| `extension/_locales/` | The interface in 62 languages |
| `helper/src/device.rs` | Finds the devices and commands them |
| `helper/src/session.rs` | Chooses how to play a video, and follows it to the end |
| `helper/src/server.rs`, `conversion.rs` | Serve a video to the device, as it is or through `ffmpeg` |
| `helper/src/captions.rs` | Writes the added subtitles for the device |
| `helper/src/hls.rs`, `site.rs` | Read HLS playlists and the answers of `yt-dlp` |
| `helper/src/browser.rs`, `install.rs` | Talk to the extension, and install the helper |

The helper also works in a terminal, which helps when a video does not play:

```bash
farscreen find
farscreen play living https://example.com/video.m3u8 hls
```

### Translations

To add a language, copy `extension/_locales/en/messages.json` into a folder named after its
[locale code](https://developer.mozilla.org/docs/Mozilla/Add-ons/WebExtensions/Internationalization) and translate each `message`.
`npm test` checks that nothing is missing. Corrections from native speakers are welcome: most translations have not been reviewed by one.

See [docs/publishing.md](docs/publishing.md) for releases.

## License

[MIT](LICENSE)
