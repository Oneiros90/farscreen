# Publishing

The helper answers only the extensions it knows, by their ID, and the Chrome Web Store chooses the ID of the version for
Chrome. So the first release goes in this order: reserve the ID, release the helper, submit the extensions.

## The first release

### 1. The repository

Push the repository to GitHub as public: the extension downloads the helper from its releases. Wait for the CI to pass.

### 2. The Chrome ID

1. Register at the [developer dashboard](https://chrome.google.com/webstore/devconsole). There is a one-time fee, and
   the Google account needs 2-step verification.
2. Run `npm run build`, choose **Add new item** and upload `dist/farscreen-chrome-<version>.zip`. Do not submit it yet.
3. In the **Package** tab choose **View public key**. Copy it, without its first and last line and on a single line, into `key`
   in `chrome/manifest.json`. The key there before the first release is only for development.
4. Copy the item ID into `CHROME_EXTENSION` in `helper/src/install.rs`.
5. Run `npm test`, which checks that the two match. Commit and push.

### 3. The helper

```bash
npm run release
```

It builds the helper for macOS here, while the release workflow builds it for the other systems and publishes it. Then try the install command of the
[README](../README.md#installing-the-helper) on a computer. The programs are not signed: the commands for macOS and Linux work
anyway, while Windows may show a warning.

### 4. Firefox, on addons.mozilla.org

1. Run `npm test && npm run lint && npm run build`.
2. Log in with a Mozilla account and [submit a new add-on](https://addons.mozilla.org/developers/addon/submit/distribution),
   choosing **On this site**.
3. Upload `dist/farscreen-firefox-<version>.zip`, and select **Firefox** only, not Firefox for Android.
4. Answer **No** when asked for the source code: nothing is minified or generated.
5. Fill in the form with the [texts below](#texts). The name and the summary are already translated.
   - Category: Photos, Music & Videos. License: MIT.
   - Tick that it needs additional hardware or software.
   - Tick that it has a privacy policy, and paste [PRIVACY.md](../PRIVACY.md).
   - Support website: the issues page of the repository.
   - Add the two screenshots in `docs/store/` from the page of the add-on.

The extension ID, `farscreen@oneiros90.github.io`, cannot change after the first submission.

### 5. Chrome, on the Chrome Web Store

Open the item made in step 2.

1. **Package**: upload the zip again if anything changed since.
2. **Store listing**: the description below, category *Entertainment*, language English, `extension/icons/icon-128.png`,
   the two screenshots in `docs/store/` and `docs/store/promo.png`.
3. **Privacy**: the [single purpose and the permissions](#permissions-for-chrome) below. No remote code. Declare *web history* and
   *website content*, tick the three certifications, and give the address of `PRIVACY.md` on GitHub.
4. **Distribution**: public, free, every country.
5. **Test instructions**: the first of the [notes to reviewers](#notes-to-reviewers).
6. **Submit for review**. Access to every site makes the review longer.

Then put the links to the two stores in the README.

## The next releases

1. Raise `version` in `helper/Cargo.toml`, `helper/Cargo.lock`, `extension/manifest.json` and `chrome/manifest.json`, and write what
   changes in [CHANGELOG.md](../CHANGELOG.md). Then run the tests.
2. Commit, push, and wait for the CI to pass.
3. On a Mac, run `npm run release`. It checks and builds the helper for macOS, which GitHub often has no computer for, and leaves it in
   a draft release. Then it pushes the tag: the release workflow adds the other systems, publishes the helper, since the extension
   downloads the latest, and submits the extension to the two stores. `npm run release -- --check` only builds, and publishes nothing.

If a store fails, run its failed job again: a version that the store already has is not sent twice. To submit without a new tag, run the
**Stores** workflow by hand:

```bash
gh workflow run stores.yml -f store=both
```

| | addons.mozilla.org | Chrome Web Store |
| --- | --- | --- |
| The extension | Sent | Sent |
| What changed, from `CHANGELOG.md` | Sent | It has no place for it |
| [Notes to reviewers](#notes-to-reviewers) | Sent | By hand, in **Test instructions** |
| [Description](#description) | Sent | By hand |
| Privacy policy | Sent, from `PRIVACY.md` | It has only the address |
| [Permissions](#permissions-for-chrome) | Part of the notes | By hand |
| Screenshots | By hand | By hand |

What is sent replaces what was written on the site. `node scripts/stores.mjs` shows it without sending anything.

The stores update the extension by themselves, but nobody updates the helper: a new extension meets old helpers.

## The keys of the stores

The workflow takes them from the secrets of the repository on GitHub. Each command asks for its value, or reads it from a file.

For addons.mozilla.org, generate the [API credentials](https://addons.mozilla.org/developers/addon/api/key/). The first value is the *JWT issuer*,
the second the *JWT secret*.

```bash
gh secret set AMO_KEY
gh secret set AMO_SECRET
```

For the Chrome Web Store:

1. In a project of the [Google Cloud console](https://console.cloud.google.com/apis/library/chromewebstore.googleapis.com), enable the
   **Chrome Web Store API**.
2. Create a [service account](https://console.cloud.google.com/iam-admin/serviceaccounts), without any role. In its **Keys** tab, add a key of
   type JSON, which is downloaded.
3. In the [developer dashboard](https://chrome.google.com/webstore/devconsole), open **Publisher > Settings**, whose title is *Account*. Copy the
   **Publisher ID**, and paste the email of the service account in the **Service account** box further down.
4. Save both, then delete the file: whoever has it can publish the extension.

```bash
gh secret set CHROME_PUBLISHER
gh secret set CHROME_ACCOUNT < the-downloaded-key.json
```

Then try them, without sending anything:

```bash
gh workflow run stores.yml -f store=both -f check=true
```

## Texts

### Summary

> Finds the video on the current page and plays it on another screen.

### Description

> Farscreen detects the video in the page you are watching: HLS and DASH streams, video files, embedded players and popular video sites. When it finds one, the Farscreen icon appears, or turns blue in Chrome. Click it and choose the device to play on, with the audio and subtitles you prefer, or with subtitles of your own from an SRT or VTT file.
>
> While the video plays on the device, the same icon has its controls on every site: pause, jump, stop, or change video and subtitles.
>
> It groups the qualities of a stream into one entry, ignores decorative and protected videos, and lists videos only when the page really has more than one.
>
> Requires a device that plays video over DLNA, such as many smart TVs, and a small open-source helper program. If the helper is missing, the extension shows how to install it. Apple TV, Chromecast and DRM-protected video are not supported.
>
> When you choose a device, the address of that video is passed to the helper on your computer, which contacts only the video's site and your device.

### Notes to reviewers

> To test: install the helper with the command shown by the extension, open any page with a video and click the icon. DLNA players on the network are listed. Without the helper, the popup shows only how to install it. No account is needed.

For Firefox, add:

> - `webRequestBlocking` is used only for `filterResponseData` on HLS playlists. The data is passed through unmodified; reading it tells a main playlist from its individual qualities, and lists its languages, without a second request.
> - `nativeMessaging` connects to the helper, whose source is in `helper/` in the public repository. It searches the network for DLNA players and serves video to the chosen one, which an extension cannot do.
> - `storage` keeps the devices found and the languages chosen.
> - Subtitles can be added by choosing an SRT or VTT file, which the extension reads.
> - `browser_action` has the same popup as `page_action`. Firefox closes a popup when a file is chosen, and only that one can be opened again afterwards.
> - `websiteContent` and `browsingActivity` are declared because the address of the chosen video, or of its page, the page title and the subtitles added are passed to the helper.

### Permissions for Chrome

> - Single purpose: to play the video of the current page on another screen.
> - Host access and `webRequest`: videos can be on any site, and their streams are recognized from the responses. Nothing is blocked or changed. Subtitles are fetched from the site of the video when the user selects them, to tell whether they can be downloaded, and when the user downloads them.
> - `webNavigation`: to forget a page's videos when the tab leaves it, and to know which site an embedded player belongs to.
> - `nativeMessaging`: to talk to the helper, which finds DLNA players and serves video to the chosen one.
> - `storage`: to keep the devices found and the languages chosen.

## Policy risk to know about

Mozilla's [add-on policies](https://extensionworkshop.com/documentation/publish/add-on-policies/) do not allow add-ons whose
*sole* purpose is launching an outside application. This one detects and selects videos, which is why the listing and the
notes lead with that. The decision is still the reviewer's.
