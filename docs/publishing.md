# Publishing

## The helper

1. Raise `version` in `helper/Cargo.toml`, `extension/manifest.json` and `chrome/manifest.json`, then run the tests.
2. Push a tag such as `v0.1.0`. The release workflow builds the helper for every system and publishes it.

The extension's install page downloads the latest release, so publish the helper before the extensions.
The programs are not signed. The commands shown on macOS and Linux work anyway, while Windows may show a warning.

The helper answers only the extensions it knows, by their ID. The Chrome Web Store chooses the ID, so before the first release:

1. Run `npm run build` and upload `dist/farscreen-chrome-<version>.zip` to the
   [developer dashboard](https://chrome.google.com/webstore/devconsole) as a new item, without publishing it.
2. In the *Package* tab, copy the public key, without its first and last line and on a single line, into `key` in
   `chrome/manifest.json`. The key there now is only for development.
3. Copy the item ID into `CHROME_EXTENSION` in `helper/src/install.rs`. `npm test` checks that the two match.

## Firefox, on addons.mozilla.org

1. Run `npm test && npm run lint && npm run build`.
2. Submit `dist/farscreen-firefox-<version>.zip` at <https://addons.mozilla.org/developers/addon/submit/distribution>, choosing **On this site**.
3. Select **Firefox** only, not Firefox for Android. No source code upload is needed: nothing is minified or generated.
4. Fill in the listing with the text below. The name and summary are already translated through `_locales`.

The extension ID, `farscreen@oneiros90.github.io`, cannot change after the first submission.

### Listing

**Category:** Photos, Music & Videos. **License:** MIT.

**Summary**
Finds the video on the current page and plays it on another screen.

**Description**

> Farscreen detects the video in the page you are watching: HLS and DASH streams, video files, embedded players and popular video sites. When it finds one, the Farscreen icon lights up. Click it and choose the device to play on, with the audio and subtitles you prefer.
>
> It groups the qualities of a stream into one entry, ignores decorative and protected videos, and lists videos only when the page really has more than one.
>
> Requires a device that plays video over DLNA, such as many smart TVs, and a small open-source helper program. If the helper is missing, the extension shows how to install it. Apple TV, Chromecast and DRM-protected video are not supported.
>
> When you choose a device, the address of that video is passed to the helper on your computer, which contacts only the video's site and your device.

### Notes to reviewers

> To test: install the helper with the command shown by the extension, open any page with a video and click the icon in the address bar. DLNA players on the network are listed. Without the helper, a page explaining how to install it opens. No account is needed.
>
> - `webRequestBlocking` is used only for `filterResponseData` on HLS playlists. The data is passed through unmodified; reading it tells a main playlist from its individual qualities, and lists its languages, without a second request.
> - `nativeMessaging` connects to the helper, whose source is in `helper/` in the public repository. It searches the network for DLNA players and serves video to the chosen one, which an extension cannot do.
> - `storage` keeps the devices found and the languages chosen.
> - `websiteContent` and `browsingActivity` are declared because the address of the chosen video, or of its page, and the page title are passed to the helper.

## Chrome, on the Chrome Web Store

1. Run `npm test && npm run build`.
2. Upload `dist/farscreen-chrome-<version>.zip` to the dashboard, with the same description. The first time, follow the steps above.
3. The store asks to justify each permission. Access to all sites makes the review longer.

> - Host access and `webRequest`: videos can be on any site, and their streams are recognized from the responses. Nothing is blocked or changed.
> - `webNavigation`: to forget a page's videos when the tab leaves it, and to know which site an embedded player belongs to.
> - `nativeMessaging`: to talk to the helper, which finds DLNA players and serves video to the chosen one.
> - `storage`: to keep the devices found and the languages chosen.

## Policy risk to know about

Mozilla's [add-on policies](https://extensionworkshop.com/documentation/publish/add-on-policies/) do not allow add-ons whose *sole* purpose is launching an outside application.
This one detects and selects videos, which is why the listing and the notes lead with that. The decision is still the reviewer's.
