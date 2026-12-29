# Privacy policy

Farscreen is a browser extension with a small helper program that runs on your computer. Neither sends anything to its
developers, and there are no accounts, analytics or advertising.

## What it reads

To show its icon when a page has a video, the extension looks at the addresses and types of what the page loads, and reads
the playlists of video streams and the `<video>` elements of the page. This stays in the memory of the browser, and is
forgotten when you leave the page.

## What it passes on

Only when you choose a video for a device, the extension gives the helper:

- the address of the video, or of the page when the video has no address of its own;
- the title of the page, which the device may show;
- the address of the site that shows the video, and the name of your browser version, which some sites require;
- the audio and subtitles you chose, and the text of those you added.

The helper uses them to play the video. It contacts only the site of the video and the device you chose, both directly.
If you installed [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [ffmpeg](https://ffmpeg.org/), the helper may run them on your
computer for the same purpose. If you add subtitles, the extension reads the file you choose.
When you select subtitles of the video, the extension checks with its site whether they can be downloaded, and downloads them if you ask. Cookies, passwords and the text of pages are never read.

To find your devices, the helper asks those on your local network to answer. While the popup is open, it asks the device you
see there what it is playing, to show you its controls. While it serves a video, only the device you chose can fetch it.

## What it keeps

The extension keeps the names and local addresses of the devices it found, and the languages you last chose, in the storage
of the browser on your computer. Removing the extension deletes them. A video being converted uses a temporary file, which
disappears at the end.

## Limited use

The use of information received from the browser complies with the
[Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/limited-use), including the
Limited Use requirements. It is never sold, never shared for other purposes, and never read by people.

## Questions

Open an issue at <https://github.com/Oneiros90/farscreen/issues>. Changes to this policy appear in the history of this file.
