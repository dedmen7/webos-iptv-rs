# SIERUS

![SIERUS • Live TV, movies, series and radio](docs/orbis-banner.png)

[![Latest release](https://img.shields.io/github/v/release/dedmen7/webos-iptv-rs?label=Download&color=ffb38b)](https://github.com/dedmen7/webos-iptv-rs/releases/latest)
[![Rust checks](https://github.com/dedmen7/webos-iptv-rs/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/dedmen7/webos-iptv-rs/actions/workflows/check.yml)
[![License](https://img.shields.io/badge/License-Apache--2.0-ffb38b)](LICENSE)

**SIERUS** is an open-source IPTV player built in Rust and WebAssembly. Bring your own authorized M3U playlist or Xtream account. No channels, subscriptions, provider accounts or API keys are included.

[Published releases](https://github.com/dedmen7/webos-iptv-rs/releases) · [Install](#install) · [Features](#features) · [Controls](#controls) · [Performance](#performance) · [Home Assistant](docs/home-assistant.md) · [Build](#build)

## SIERUS 1.5.5

- **Series with the same name.** SIERUS checks the series year, release date and year in the title before inferring an IMDb ID. It skips conflicting SubDL filenames and release names before downloading an episode subtitle.
- **Episode subtitles.** SIERUS uses the parent series IMDb ID when available, including title and year matches in the optional personal index. It also searches by series name without trailing provider year and region tags, keeping the requested season and episode.
- **Episode lists.** Pause on a series tile for a moment and SIERUS prepares its episode list. Opening the show reuses the same request as the new episode check. Recent lists open from the device, including after an app restart when local storage is available.
- **Connection recovery.** SIERUS retries a temporary failure once. If the provider stays offline, you can still browse the last saved list or choose **Try again** on the series page. Playing an episode still requires a working stream.

- **New episodes.** Open **Series → For you** to find the next episode of a show you follow or have caught up with. If an episode arrives while you browse, your selection stays in place.
- **Radio.** Press **Left** at the start of any row to open the menu. Return to the same station, preview stations with the channel keys and press **0** to switch back.
- **Playback.** Movies and episodes starting from the beginning keep the loading screen up until the picture advances. On supported players, a muted lead-in can run faster when resuming. The player also checks for stale subtitles after a stall or a jump in playback time.

### Highlights through 1.5.0

- **Playback and captions (1.1).** On compatible titles SIERUS ranks complete versions by screen resolution, sound and observed reliability. A 45-second stretch of uninterrupted playback counts toward the next selection. Up to 48 observations stay on the device for 12 hours. Recovery protects embedded text tracks and retries missing cues using the local subtitle file. An episode with a validated end-credit marker can offer the next episode early, without opening another stream.
- **Discovery (1.2).** Open a cast or director name to explore titles in the loaded catalogs. The match percentage estimates how well a recommendation fits your profile using genre preferences and past viewing. It is independent of the IMDb rating. Look for missing numbered parts in collections, new episodes of followed shows at profile selection, and up to three suggestions in **This weekend**. A valid trailer link adds a preview and phone QR code for regular profiles.
- **Shared progress (1.3).** An optional self-hosted relay connects matching profiles on separate devices. The existing one-time QR and file transfers remain available.
- **Live guide (1.4).** Open the full guide during playback. Press **Left** from a channel name, then **Up** from the time selector to reach **Sports today**, **Small picture** and **Two channels**. Browse sports twelve at a time with the arrows or channel keys. Open a current program for replay from the beginning when the provider offers catch-up. The channel manager learns which channels you watch **At this time** after 30 seconds of playback.
- **Home (1.5).** Set a sleep timer, optional nighttime volume, daily Kids allowance and bedtime. Settings also shows playback diagnostics and your local year in review once you start watching movies or shows.

A 4K movie can report an incomplete seek range or take several seconds to report its duration. SIERUS keeps your requested position while that information arrives. Two quick presses of Rewind target the same point as a single 20-second rewind. If the requested time stays outside the available ranges, the player lets the movie continue and protects the saved position. A second seek while paused can clear a stale caption without downloading the file again.

If an established stream fails, SIERUS first tries to reconnect. After a repeat failure, it can resume on a verified alternative from the same provider. A compatible version must be available before playback starts. Manual audio and subtitle choices take priority.

**Similar movies** and **Similar series** combine available online recommendations and local matches. Your active profile influences the order. The player skips completed, dismissed and future titles, groups duplicate editions and distinguishes a title on your list from one you watched. Back returns to the row you selected, even if the same movie appears in a collection. The player limits the number of open detail pages it keeps in memory.

### Downloads for 1.5.2

| Platform | Download | Installation |
| --- | --- | --- |
| LG webOS 5.0+ | [LG installer (.ipk)](https://github.com/dedmen7/webos-iptv-rs/releases/download/v1.5.2/com.dedmen7.orbisiptv_1.5.2_all.ipk) | Use Developer Mode. The app ID stays the same across updates. The public installer excludes the personal IMDb index. |
| Samsung Tizen 6.5+ | [Unsigned widget (.wgt)](https://github.com/dedmen7/webos-iptv-rs/releases/download/v1.5.2/sierus-1.5.2-tizen-unsigned.wgt) | Developer preview. Sign it for your device. Remote tests use a Tizen bridge in Chromium. |
| Desktop and compatible browsers | [Web player (.zip)](https://github.com/dedmen7/webos-iptv-rs/releases/download/v1.5.2/sierus-1.5.2-web.zip) | Serve locally or via HTTPS. Tested in Chromium, Firefox and WebKit. |

See the [release notes](https://github.com/dedmen7/webos-iptv-rs/releases/tag/v1.5.2) and verify your download with [SHA256SUMS](https://github.com/dedmen7/webos-iptv-rs/releases/download/v1.5.2/SHA256SUMS). Playback depends on your device, codecs, provider and network.

## Features

### Start watching

- Pick a viewer each time the app starts. Add profiles directly on the TV. The limit is **five profiles including Together and Kids**. If an earlier installation saved more, those viewers remain accessible.
- Switch between regular profiles in Movies or Series without downloading the catalog again. Profiles share sources and catalogs. Each viewer keeps their own progress, watched status, My List, subtitle choices, recent searches, favorite genres and recommendations.
- Choose **Kids** on the opening screen to see only the movies and series you approve. Kids has separate playback progress and subtitles. Search and live TV are unavailable there. Press **Back** from the Kids home screen to return to the profile picker.
- Open a title in a regular profile and select **Allow for kids** or **Allow entire series for kids**. Set a four-digit parent PIN at the first approval or in **Settings**. Until then, Kids is empty and other profiles are open. Once set, the PIN protects regular profiles and settings at startup and when leaving Kids. Kids always opens without a PIN.
- Add and switch between sources. An M3U link provides channels and radio. Xtream provides the movie and series catalogs when your subscription includes them. Add an XMLTV guide URL if needed. Refresh from Settings.
- The interface follows the system language in English, Dutch, German and French. The side menu works with a remote, keyboard or pointer.

![Five viewer profiles with sample names](docs/sierus-viewers.png)

### Profiles and transfers

- On the opening screen choose **Rename profile**, pick a regular profile and save the name. The viewer keeps the same history and preferences. Select **Settings** on that screen to set up a TV before choosing a viewer.
- During browsing, open the left menu and select the profile icon above **Settings** to switch viewers. To change the IPTV account, use **Settings → TV source**. You can rename the active source in the **Name** field and save it.
For a paired transfer or an imported backup, **Update progress** merges newer viewing positions for matching sources and profiles. The receiver keeps its settings, logins, and local media links. This is a one-time import. The backup still contains account credentials, so share it only between your own devices.

#### Automatic sync with your own relay

Sync is off by default. It requires a running server you control. On the server, choose a private database path outside the web root and run these commands with Python 3. The first command initializes the database and prints the household pairing code once.

~~~sh
python3 scripts/relay.py --db /private/path/household.sqlite --init
python3 scripts/relay.py --db /private/path/household.sqlite
~~~

The service listens on 127.0.0.1 port 8791. Publish only its /v1 endpoint through your own HTTPS reverse proxy. Keep the code private. In **Settings → Sync across TVs**, enter that HTTPS URL including /v1 and the same code on each TV. Match the source account and the viewer ID and name on both devices. A paired transfer can establish matching profiles.

SIERUS syncs watch positions, completed titles, My List, ratings and playback defaults for the active regular profile. Pausing a movie or episode sends the confirmed position. Newer changes win. If a simultaneous write conflicts, SIERUS reads the newer revision on retry. The player defers inbound changes during playback. If a device is offline, reopen that profile online or choose **Sync now** before switching devices. Keep device clocks accurate.

The relay stores encrypted records, a scope identifier, a revision counter and an authorization token derived from the pairing code. Source credentials, playable links, subtitle files, API keys, Kids settings and local diagnostics stay off the relay. The service supports a single household, up to 128 profile and source combinations, and 512 KiB of unencrypted data per combination. Disconnecting a TV removes its link. The server owner controls deletion of the database and any backups.

#### Two LG TVs on the same home network

1. Open **Settings → Transfer to another TV** on both TVs. On the old TV select **Send**, scan the first QR code with your phone and open the local page. Both TVs need to be on the same private IPv4 subnet and able to reach each other. Use a trusted home network. If the TVs are on different subnets, even in the same home, choose **Using a file** instead.
2. On the new TV select **Receive**. On the phone page, tap **Take a photo of the QR code** and frame the entire second code. Each QR code expires after three minutes. Once paired, you have a fresh three minutes to compare codes and send the copy. The phone decodes the photo locally and sends only the destination address, session path and public key to the old TV.
3. Compare the code on both TVs. If anything differs, cancel on both. When they match, select **Send** on the old TV. The TVs derive a one-time key using X25519 and HKDF-SHA256. The old TV sends an encrypted copy directly to the new one. No cloud account or recovery code is required.
4. Check the counts on the new TV. **Replace all** replaces its profiles, IPTV sources and viewing history, then restarts SIERUS. You can still cancel here. The old TV keeps its data. Export a backup of the destination first if you need to keep its old data.

#### Different networks or file backup

- In **Settings → Transfer to another TV**, choose **Export**. On LG, scan the QR code on a trusted home network and download the encrypted file to your phone within three minutes. Keep the recovery code shown on the TV separate from the file. Anyone with both can access your IPTV account.
- On the destination TV choose **Import** and scan its new QR code while connected to that TV’s network. Select the file on the phone and enter the recovery code on the TV. Check the counts before choosing **Replace all**. This replaces the destination's profiles, sources and viewing history, then restarts the app. Make a separate backup of the destination first if needed.
- The backup includes IPTV logins, profiles, preferences, lists, watched items, resume points, subtitle choices and saved timing. The parent PIN and Kids approvals stay on each device. The backup excludes the Home Assistant webhook, API keys, cached downloads and device encryption keys. Integrations on the destination keep their existing settings. Both methods allow up to 8 MiB of uncompressed data and 2 MiB per encrypted copy. Browsers use their own download and file picker. TV browsers with limited file access may require a different device.

### Live TV and radio

**Small picture** resizes the current video next to the program summary. **Two channels** starts a second muted native player only after you select a different channel name. It requires two streams from the provider and a device capable of decoding both. Press **Back** to close the second picture. A memory warning releases it and reduces poster loading. The sports filter uses available guide categories and title keywords. Events may be missing or mislabeled by the feed.

- Open **Channels** or hold **OK** on a channel to edit its name, logo, or guide ID. You can move or hide channels, group duplicates, choose a preferred feed, and revisit recent channels. Leave a field blank to restore its original value.
- In the full guide, move horizontally across time. Select a future show to set a reminder. Reminders appear while SIERUS is open. They do not wake the TV. Replay depends on your provider’s archive.
- If the live stream exposes a seekable window, open the controls, focus a playback button and press **Up** to reach the timeline. Seek with **Left** and **Right**. SIERUS does not record a local copy.

- Browse groups, favorites, program progress, current and upcoming shows. Open the eight-channel quick guide while watching, page through the full guide, search programs or watch past shows where your provider offers catch-up.
- Jump by channel number, return to the last channel, or use channel up and down. Hold **CH+** or **CH−** to preview channel names and release to tune the last one. A timeout handles remotes that omit the release event. Returning to the list leaves the stream closed until you select a channel or move focus. A newly focused channel can preload before you press OK.
- The player caches a startup list and learns which supported stream variant starts fastest. After a slow 1080p start, it can try one Full HD feed on the next tune if the station name, region and guide ID match. It opens one stream at a time, checks the actual resolution, and falls back to the original if the trial fails. Reuse requires a measured improvement of at least 800 ms and 25% at equal or higher resolution. Startup timeouts, retries and fallback streams help recover from stalls.
- Radio has its own section and favorites. While listening, **CH+** and **CH−** follow the current list, including search results. Hold a key to preview names and release to tune. Enter a station number and press **OK** to jump within that list. **0** switches between the last two stations that played on this source.
- Press **Back** to cancel a channel preview or a partially entered number. When you exit playback, Live TV and Radio select the current channel or station, even if you changed pages. If the selection is outside the current filter, the full list opens at that station.

### Movies, series and search

- Look for recently added titles, movies under 90 minutes, and related installments in release order when the catalog provides enough information. **Popular this week** uses provider counts or, with a configured TMDB token, weekly trends matched to your library. The personal IMDb build can also show hidden gems.
- **Series → For you** checks your provider for new episodes of shows you follow or have caught up with. A new episode appears at the top with its season and episode number. If you have already scrolled down, a short notice appears without moving your selection. Press OK to start the next episode after a finished one. If you stopped during the credits, OK opens the series and keeps your position.
- Choose **Follow show** to track a show before you finish it. Checks are per profile and provider. SIERUS checks up to three shows in the background on a visit and reuses successful checks for 15 minutes. **Hide from Continue Watching** keeps the saved position. Open the title again to restore it to the row.
- Choose a subtitle preference and automatic or manual episode playback per profile in **Settings**. Press **Back** during the ten-second countdown to stay on the current episode. Kids requires a manual choice. **Skip intro** appears only for episodes with usable intro times.
- After Match, you can save a shared pick and revisit previous matches. In the parent controls, open **Approved titles** to review or revoke access.

- Open **Tonight** in Movies or Series to pick a mood, set a time limit or let the TV pick one title. A time limit requires a known runtime. The home cinema filter uses provider title labels. Hidden gems requires the optional IMDb index.
- **SIERUS Match** combines two regular profiles, favors shared interests and skips titles both have watched. With just one profile, two people can share its suggestions.
- **Vote on TV** is selected first after you pick two profiles. Use the arrows and OK to mark or unmark any of the twelve suggestions. Move down to **Pass the remote**. The second viewer starts with a clear screen. Choose **Show matches** to see only shared picks. Back ends the round. These choices stay in memory and leave both profiles’ ratings unchanged.
- **Vote with two phones** is optional on LG. Connect both phones to your trusted home network. Scan the same QR code on each phone, tap **Join** and vote independently. Match opens a local web page and needs no download. The QR code includes an invitation for two phones that expires after ten minutes or when you close the round. Keep it private. Phones on another private subnet can join if your router allows them to reach the TV. Choose a mutual like on the TV to open its details. Playback stays with the active viewer.
- Rate a movie or series **Not for me**, **Like** or **Love it** in its details. The latest 100 ratings per profile and source inform recommendations along with recent viewing, favorite genres and available cast and director credits. You can clear a rating in the same menu.
- Browse **For you**, all titles, recent releases, seasonal collections, top-rated picks, recommendations and new episodes for series you follow. Content and release dates depend on your provider. Add an optional TMDB token for related titles that can be matched to your library.
- Resume a movie or an episode, play the next episode, mark titles watched or unwatched and keep movies and series in My List. **Continue Watching** uses progress saved for the active profile and source. You can resume before the full catalog arrives. On LG TVs, SIERUS passes the saved position to the native player when opening MP4 and MKV files, checks the playback clock, and seeks if the player ignored it. If a resume stalls or the connection drops before playback advances, SIERUS can reconnect up to twice at the saved position. It keeps the selected subtitle track and timing. Pausing suspends recovery and seeking cancels it.
- A movie is marked watched and removed from Continue Watching once playback reaches 90% and at most five minutes remain. Playback continues through the credits. You can change the watched status on the movie page. Episodes still require the end of playback.
- Filter by genre. Categories appear when genre data is sparse and multiple provider groups are available. An English-only filter for movies and series is on by default and can be turned off in Settings.
- Search from the sidebar with two or more characters. **All** groups matches by section and shows up to three per section. Move right to **View all**. Search within the current section or genre and combine title, genre and year.
- Press rewind or fast-forward several times to adjust a single destination. SIERUS checks that the player reaches it before saving progress. During a stall or seek, it hides stale subtitles and checks the playback clock before showing them again.
- The catalog uses local snapshots, incremental loading and on-demand artwork. If the initial movie or series download is interrupted or the server is temporarily unavailable, SIERUS retries once. Use **Refresh** on the error screen to try that section again. Live TV and radio remain available while viewers share the movie and series cache.

### Audio, subtitles and home automation

- Open **Audio** in the playback controls. **Automatic** prefers a main English track for movies and series, skipping labeled commentary and audio descriptions. For similar mixes, SIERUS favors 5.1 for TV playback. Live TV keeps the channel’s default.
- Choose a track to remember it for this profile, provider and movie or series. Choose **Automatic** to clear the override. The menu shows tracks the device makes available. For matching Xtream MKVs, SIERUS checks small header ranges in the background on the details screen and caches the result for up to 12 hours. Playback never waits for this scan. For MKVs without a supported subtitle timeline, SIERUS can reuse a recent audio header when resuming. If the results are unavailable, it starts the original version.
- By default, SIERUS chooses one complete file, preferring the highest resolution within the video width reported by webOS and English Dolby Digital or Dolby Digital Plus 5.1. The menu resolution is independent of the video resolution. It checks the title, release or series identity, episode and runtime. If the playback clock stalls at startup, it can try up to two verified alternatives at the saved position. Once a fallback plays steadily, reopening the title within two minutes tries that file first. Manual track choices, pausing and seeking take priority. **Settings → Audio → Dolby Digital 5.1 · Other versions** optionally combines compatible video with English AC-3 from another version. This needs a matching cut and consistent timing across eight sections. Reading two interleaved files can use considerably more bandwidth. If the check or playback fails, SIERUS uses the single file. An interrupted combined session blocks that combination for up to 12 hours. Matching timestamps do not guarantee lip sync.

- **Subtitles** offers quick picks for English CC and Dutch. Automatic matching checks available tracks, then SubDL, with OpenSubtitles as a fallback. Online sources use your own keys and provider limits apply. Automatic selection skips invalid or mismatched files for up to 24 hours. You can retry a file manually at any time.
- Movie searches remove common quality labels and trailing cast credits, keep the year separate and use an IMDb ID when available. With a consistent release year, the player can also try a title without a provider-added collection number. A successful alternative can be remembered locally for up to seven days per provider.
- For movies without a named cut, automatic online title matches skip subtitles labeled Extended, Director’s Cut or Unrated. You can still select those files under **Other versions**.
- Press **OK** on the active language or choose **Other versions** to browse embedded tracks, provider files and matches from both configured sources. Use **Up/Down** to browse and **Left/Right** to switch languages in the list. A check mark identifies the current file. **OK** applies the highlighted file and remembers it for this profile and title. **Back** returns without changing the selection.
- Matching considers the title, episode, release and edition. Compatible streams can use OpenSubtitles file hashes. Adjust size to 100%, 120% or 150% and timing in half-second steps. When audio is accessible, the player can check timing in sections and remember matching corrections. Different cuts, inaccessible audio and missing captions can still prevent a match.
- Movies and episodes with external subtitle sources can prepare captions before playback. The player allows up to four seconds to find a match, check the duration and apply saved timing. Playback starts automatically. Press **Back** to cancel. A late track waits for playback to advance. The webOS player skips live audio capture, so the loading screen cannot establish a new speech alignment for an unknown cut.
- [Connect Home Assistant](docs/home-assistant.md) to receive playback type and state. For example, dim the lights during a movie and restore them when switching to live TV. The webhook is optional.

<details>
<summary>Subtitle controls</summary>

![Subtitle panel with timing and size controls](docs/orbis-subtitles.png)

</details>

## Controls

| Key | Action |
| --- | --- |
| Left at the beginning of a row | Open the sidebar |
| Up / Down, OK | Move and select |
| Right or Back in the sidebar | Return to your selection |
| Yellow or / | Search the current section |
| Green | Toggle a favorite on a supported item |
| Channel + / − or Page Up / Down | Switch live channels or radio stations, or page through lists and guides |
| 0 during live TV or radio | Switch between the last two channels or stations. TV and radio have separate histories. |
| Up / Down during live TV with controls hidden | Open the quick guide / show playback controls |
| Hold OK on a live channel | Open the channel editor |
| Arrows / OK in Match | Move between suggestions and toggle a pick. Move down past the last row to finish your turn. |
| Back / OK during playback | Hide / show the controls, including while paused |
| Play, pause, play/pause, stop, rewind, fast-forward | Use dedicated media buttons when the platform forwards them |

## Install

Use the [multilingual installation guide](distribution/install.html) included with the release. Verify downloaded files against the matching `SHA256SUMS`.

### LG webOS

1. Enable [Developer Mode](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app), turn on Key Server and pair the TV with webOS Dev Manager or the LG webOS CLI.
2. Install the IPK over the existing installation. The name changed from Orbis to SIERUS. The app ID remains `com.dedmen7.orbisiptv` so you can keep your existing data. Close the old version and reopen the app. Extend Developer Mode before it expires.
3. Choose a viewer. Enter the source manually or select **Show QR code**. On the same trusted network, scan the code, enter the source, then select **Send to TV** within three minutes. Review the provider on your TV and select **Save**. You can also use **Settings → TV source → Set up with phone**. Supported Xtream links can enable the movie and series catalogs.

```sh
ares-install --device lg-tv ./com.dedmen7.orbisiptv_1.5.2_all.ipk
ares-launch --device lg-tv com.dedmen7.orbisiptv
```

The LG-only setup service delivers the phone form over local HTTP. The phone encrypts the submitted data with a one-time key from the QR code. A party able to modify the form in transit could read your input. Use a trusted network or enter the source directly on your TV.

### Samsung Tizen developer preview

The WGT contains the web player, [remote key registration](https://developer.samsung.com/smarttv/develop/guides/user-interaction/remote-control.html) and a Samsung TV manifest. It is unsigned. Create a [Samsung TV certificate profile](https://developer.samsung.com/smarttv/develop/getting-started/setting-up-sdk/creating-certificates.html) for the target device, enable developer mode on the TV, pair it with the Samsung TV SDK and permit app installation. Keep your signing keys private.

Extract the WGT into an empty folder. Replace the sample profile and device names below with the names in your [Tizen CLI](https://developer.samsung.com/smarttv/develop/getting-started/using-sdk/command-line-interface.html). Check the filename printed by the packaging command before installing.

```sh
unzip sierus-1.5.2-tizen-unsigned.wgt -d widget
tizen package -t wgt -s MyTvProfile -- widget
tizen install -t MyTv -n SIERUS.wgt -- widget
```

Use manual M3U or Xtream setup. This build uses HTML video with native HLS where available and a bundled [hls.js](https://github.com/video-dev/hls.js) fallback via Media Source Extensions. It does not use LG services. Device-specific playback, storage and signing still need verification on a TV.

### Web

Extract the ZIP and serve **only the extracted folder**. With Python 3 installed, run the following and open [SIERUS locally](http://127.0.0.1:8080/).

```sh
unzip sierus-1.5.2-web.zip -d sierus-web
python3 -m http.server 8080 --bind 127.0.0.1 --directory sierus-web
```

Use a dedicated HTTPS origin you control for other devices. The app needs WebAssembly, Web Crypto and IndexedDB. Use manual setup. Your provider must allow [cross-origin requests](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CORS) for the catalog and any streams fetched by hls.js. HTTPS pages can block HTTP providers. There is no central proxy. A TV browser may support different codecs and keys from a desktop browser.

### Privacy

Opening a trailer contacts the YouTube privacy-enhanced embed and shows a QR code as a fallback if the player is unavailable on your TV. The local year in review counts active viewing time, distinct films and shows (up to 2,048 each) and time per genre for the current year, viewer and source. Earlier viewing before this upgrade is excluded. The daily Kids budget follows the local date on this device. Bedtime ends at 7 AM. Night volume lowers the player's volume between 10 PM and 7 AM on compatible devices. The sleep timer stops playback and leaves the television on.

The optional LG voting page uses HTTP on your local network. Use a trusted network. The first two browsers to join receive up to 12 title cards with available year, duration and score. The TV keeps votes in memory for up to ten minutes, ending the round when you leave voting. Phone votes do not change profile ratings. The page uses a temporary cookie to reconnect and receives no playlist links or login details.

Settings, ratings and viewing history are encrypted in local storage. Catalog and image caches are separate. SIERUS can reuse episode lists for 15 minutes before checking for updates. It keeps up to 16 encrypted lists of up to 512 KiB each on the device and ignores entries older than seven days. The account and series must match. Kids filters apply every time a list opens.

Clearing site data or uninstalling the app can remove profiles and progress. The player contacts your providers and image servers directly. Configured integrations can send title or stream information to metadata and subtitle services. Home Assistant receives playback type and state. Keep credentials, webhook URLs and provider links out of issues and screenshots.

## Performance

**Local comparison against 1.0.0.** Median and 90th percentile in milliseconds over 15 runs per build in desktop Chromium 159, using the same generated media and catalogs. These differences are small. Actual playback depends on network latency, media format and TV hardware.

| Action | 1.0.0 median / P90 | 1.5.0 median / P90 |
| --- | ---: | ---: |
| Show the first channel row, 10,000 channels | 90 / 93 | 89 / 94 |
| Click a channel to first video frame | 48 / 64 | 48 / 48 |
| Open 10,000 movies | 48 / 56 | 46 / 55 |
| Search movies | 13 / 13 | 13 / 14 |
| Open 5,000 series | 32 / 41 | 31 / 42 |
| Search series | 13 / 14 | 13 / 14 |

**4K resume on 1.5.0.** All five H.264 runs reached the saved frame at 20.375 seconds and advanced by another second using one media request. With English CC enabled, the 4K-labeled fixture took 0.926, 6.325 and 14.322 seconds to reach the saved frame for response delays of 0.5, 6 and 14 seconds. With 4× browser CPU throttling, the catalog test kept 12 titles per page and at most two poster requests in flight.

### Earlier benchmarks

**Local comparison against 0.9.2.** Each cell shows the median and 90th percentile in milliseconds over 15 runs in desktop Chromium 159. The two builds used the same generated data and local media. The catalog timer ends when the results page appears. Search starts in a loaded catalog.

| Action | 0.9.2 median / P90 | 1.0.0 median / P90 |
| --- | ---: | ---: |
| Show the first channel row, 10,000 channels | 93 / 107 | 92 / 99 |
| Click a channel to first video frame | 48 / 64 | 48 / 64 |
| Open 10,000 movies | 50 / 54 | 48 / 56 |
| Search movies | 12 / 14 | 13 / 14 |
| Open 5,000 series | 38 / 47 | 33 / 40 |
| Search series | 12 / 13 | 12 / 14 |

**4K resume on 1.0.0.** The [local playback test](tests/uhd-resume.cjs) uses a generated 3840 × 2160 H.264 file with simulated response delays. With captions enabled, the public build reached the target frame at 20.375 seconds after 0.858, 6.306 and 14.314 seconds for delays of 0.5, 6 and 14 seconds respectively. Each case used one media request. These figures measure browser behavior and exclude the LG hardware decoder and a production IPTV network.

[Download the 0.1.126 benchmark samples](https://github.com/dedmen7/webos-iptv-rs/releases/download/v0.1.126/benchmarks.json) for the public player. The tests use a local video and synthetic channel, movie and series catalogs.

**Local playback comparison, 0.1.87.** The median time to the first channel row was 110 ms in SIERUS, 98 ms in Orbis and 152 ms in webOS IPTV Player. The three click-to-frame medians ranged from 58 to 62 ms on the same local video.

| Production web bundle | First channel row, median / P90 | Click to first video frame callback, median / P90 |
| --- | ---: | ---: |
| SIERUS 0.1.87 (LG bundle) | 110 / 122 ms | 62 / 64 ms |
| [Orbis 0.1.76](https://github.com/dedmen7/webos-iptv-rs/tree/d72b32b1e74644e61cd68faf433656cbf1acebba) | 98 / 104 ms | 58 / 64 ms |
| [webOS IPTV Player 1.18.0](https://github.com/lennylxx/webos-iptv-player/tree/21c92f676f0c6a030141368abc38d2432da5e463) | 152 / 158 ms | 62 / 65 ms |

| SIERUS catalog test | Open section, median / P90 | First search in loaded catalog, median / P90 |
| --- | ---: | ---: |
| 10,000 movies | 74 / 81 ms | 12 / 13 ms |
| 5,000 series | 57 / 81 ms | 12 / 12 ms |

These measurements isolate the app and browser. Real-world IPTV startup includes network latency, provider load, buffering, keyframe intervals and TV decoding. They do **not** predict live channel switching time on an LG or Samsung TV. IBO Player, TiviMate, Sparkle and IPTVX were not measured under the same conditions, so no numbers are assigned to them.

<details>
<summary>Method, raw data and how to repeat the tests</summary>

- Apple M4 Max, macOS 27.0, Chrome 159.0.8154.59 via Playwright 1.64.1, headless at 1920 × 1080. Each case had one warm-up and 15 measured runs in fresh browser contexts. Lower is better. P90 uses nearest rank.
- [Player comparison](scripts/benchmark.cjs) rotates the order of the three builds. All use the same local M3U and 10-second 640 × 360 H.264/AAC clip at 25 fps via loopback HTTP. The list timer starts at navigation, includes automatic viewer selection when present and stops at the animation frame after the first matching row has layout. The second timer starts at the row click and stops at the first browser video frame callback for that stream. It excludes time spent choosing a channel and does not measure panel scanout.
- [Catalog test](scripts/catalog-benchmark.cjs) supplies synthetic Xtream responses with no artwork. It times the section click until pagination has layout. With that catalog loaded, a single input event searches for the unique last title. The timer stops at the animation frame with a matching result. Typing time is excluded.
- [Download individual samples](https://github.com/dedmen7/webos-iptv-rs/releases/download/v0.1.87/benchmarks.json). To repeat the comparison, build the two Rust revisions with the web-only command below. Build the linked TypeScript revision in its own checkout with `npm ci` and `npm run build`. Supply the three resulting directories in the order shown. Use FFmpeg with libx264 and AAC.

```sh
sh scripts/media-fixtures.sh target/media
BROWSER_CHANNEL=chrome node scripts/benchmark.cjs target/media/sample.mp4 dist ../orbis/dist ../webos-iptv-player/dist
BROWSER_CHANNEL=chrome node scripts/catalog-benchmark.cjs
```

</details>

## Build

Use an unmodified checkout. Leave `ORBIS_SUBTITLE_PROFILES_JSON` unset for distributable builds. The LG package uses the webOS CLI. The web and Tizen outputs only need the web bundle plus the pinned player dependency and Python 3.

```sh
rustup toolchain install 1.96.0 --profile minimal --component rustfmt,clippy --target wasm32-unknown-unknown
rustup toolchain install nightly-2026-11-26 --profile minimal \
  --component rust-src --target wasm32-unknown-unknown
cargo +1.96.0 install wasm-bindgen-cli --version 0.2.130 --locked
npm install -g esbuild @webos-tools/cli
cargo +1.96.0 run --locked --bin package
# Or build just the shared web files and local LG service
cargo +1.96.0 run --locked --bin package -- --web-only
npm ci --prefix distribution/portable --ignore-scripts
python3 scripts/portable.py
```

Packages are written to `target/package/`. The Tizen archive has no signing credentials. The web and Tizen packages bundle hls.js locally. LG uses its native player.

### Personal IMDb recommendations on LG

Standard builds label the provider's Top Rated list. For individual, non-commercial use you can build a separate LG package from the [official IMDb datasets](https://developer.imdb.com/non-commercial-datasets/). Review [IMDb's usage terms](https://help.imdb.com/article/imdb/general-information/can-i-use-imdb-data-in-my-software/G5JTRESSHJBBHTGX) first. Save `title.basics.tsv.gz` and `title.ratings.tsv.gz` together outside the checkout. Add `title.crew.tsv.gz` for directors and writers and `title.principals.tsv.gz` for cast. Use files from the same daily update.

```sh
cargo +1.96.0 run --release --locked --bin package -- --personal-imdb /path/to/datasets
```

The IPK in `target/personal-imdb/` contains a local snapshot. Keep it private. Rebuild with fresh files to update it. The public package directory, browser files and backups do not contain this index.

In **Tonight → For you**, rate a film in its details and return for suggestions based on that profile. A card can explain that a director, writer or cast member also worked on a title you liked or watched. Matching uses the first listed director and writer and up to three credited actors per title. Only recurring contributors need local identifiers. The app combines the available genres and uses the IMDb runtime when a movie has no usable provider runtime. A series runtime is never assumed to be the duration of a specific episode.

For personal discovery, smaller vote counts have less influence on ranking. SIERUS blends scores toward 6.7 with an initial weight of 3,000 votes and spreads similar titles and repeated directors across the shortlist. These choices do not change the IMDb ratings shown on screen. Only titles in your current catalog can appear. Matching stays on the TV and does not send viewing history to IMDb.

In Top Rated you can keep a genre or provider group selected while switching between the highest ratings and the newest releases. The personal build adds a vote count sort and a Popular picks row when the most voted titles differ enough from the highest rated ones. Votes are lifetime IMDb votes. They do not measure current streams.

Top Rated in this build requires at least 7.0/10 and 1,000 votes. Equal scores are ordered by vote count. SIERUS checks an IMDb ID first. When unavailable it requires a unique title, kind and year match. Unmatched titles remain in the catalog without a rating.

Information courtesy of IMDb (https://www.imdb.com). Used with permission.

### Tests

Run `cargo +1.96.0 test --locked` and the [Rust checks](.github/workflows/check.yml). For browser checks, make Playwright, jsqr and pngjs available to Node. Install the Playwright browsers. The media smoke test takes an **extracted** web or Tizen package, a fixture directory from the benchmark steps, and the engine name. Use Chrome with H.264/AAC support for Chromium tests. On systems with HEVC and AC-3 support in WebKit and libx265 in FFmpeg, run the additional `node tests/uhd-resume.cjs --webkit-hevc` check. It measures the first resumed frame, an active caption and audio track selection. Surround output requires a physical test.

```sh
for suite in remote live-tools catalog-recovery series-cache storage discovery-plus profile-sync continuity caption-fallback shelves presentation viewing relay; do
  BROWSER_CHANNEL=chrome node "tests/$suite.cjs" || exit 1
done
TV_CPU_SLOWDOWN=4 BROWSER_CHANNEL=chrome node tests/catalog-pressure.cjs
BROWSER_CHANNEL=chrome node tests/search.cjs
BROWSER_CHANNEL=chrome node tests/opening.cjs
BROWSER_CHANNEL=chrome node tests/header-reuse.cjs
BROWSER_CHANNEL=chrome node tests/uhd-resume.cjs
BROWSER_CHANNEL=chrome node tests/family.cjs
BROWSER_CHANNEL=chrome node tests/evening.cjs
BROWSER_CHANNEL=chrome PHONE_BROWSER=webkit node tests/evening.cjs
BROWSER_CHANNEL=chrome node tests/phone.cjs
BROWSER_CHANNEL=chrome PHONE_BROWSER=webkit node tests/phone.cjs
BROWSER_CHANNEL=chrome node tests/portable.cjs sierus-web target/media chromium
node tests/portable.cjs sierus-web target/media firefox
node tests/portable.cjs sierus-web target/media webkit
BROWSER_CHANNEL=chrome node tests/portable.cjs widget target/media chromium
```

The Match test exercises both remote turns with and without the LG phone service. It also checks the QR invitation, two mobile votes, undo and round cleanup. The phone transfer test uses two simulated LG sessions, separate loopback services and a phone browser. It decodes the rendered QR codes and checks cancellation, encrypted transfer, file recovery and confirmation on the receiving device. The Tizen test simulates key registration and exit. The portable tests exercise HLS with a separate audio playlist, direct MP4 playback, channel changes, pause, resume, stop and profile persistence.

The UHD test uses FFmpeg with libx264 and AAC to generate a short 3840 × 2160 clip. It checks delayed requests, decoded frames at the saved position and active captions in Chrome. Set `FFMPEG` if the executable is outside your path. To measure a previous build, run the same script with `--baseline`. These local results do not measure TV hardware or provider response times.

### Local subtitle analysis

With **Auto-sync** enabled, SIERUS checks for constant offsets and gradual drift in external subtitles when preparing an MKV movie or episode. It reads a 64 KiB header and, if needed, up to 3 MiB of the seek index before opening the video. The probe has a 1.6 second budget within subtitle preparation. Skip preparation to start playback immediately.

The TV runs a self-contained Rust matcher. It compares dialogue starts across six parts of the file against indexed English and Dutch text tracks. It tests common speed differences between 23.976, 24 and 25 fps. If one clock does not fit, it looks for multiple edits, including a return to the original timing. It accepts a one-to-one match only when every line agrees with its corresponding timestamp within 180 ms. For incomplete indexes, it checks overlapping windows and looks for a unique cut. If two lines compete for one timestamp, the matcher checks the dialogue order from both directions. A single timestamp cannot confirm both sides of an edit. Where neighboring captions do not overlap, the matcher can use their end times to rule out cuts that introduce substantial overlap.

When individual tracks fail, the player can combine complementary indexes for a constant speed and offset or for multiple edits. It skips indexes that are too short to compare and rejects conflicting evidence. Both recovery paths require at least 75% coverage and a distinct match within 180 ms for every retained timestamp. They use the existing index without a second stream, a speech model or a companion computer. For multiple edits, each section needs at least 160 subtitle lines and the same playback speed. The player verifies the corrected timing against the original index before saving it. Short sections, ambiguous cuts, conflicting tracks and unavailable byte ranges can leave the timing unchanged.

If comparable timing data fails to confirm an automatic pick, SIERUS spends up to 1.2 seconds checking one alternative in the same language, keeping English CC when requested. It prefers available candidates and can query a configured source. This can consume one additional provider download. Only a verified alternative can replace the original during recovery. The player keeps the original if it fits the duration and recovery fails. Picking a specific file pins that choice.

The encrypted library stores a correction per viewer and subtitle choice. Reuse requires a matching media header and size, playback duration and subtitle text. Pause, resume and seeking keep the same clock. A manual half-second adjustment disables automatic updates and keeps the existing speed correction. Turn **Auto-sync** back on to retry with the available index.

For streams that do not expose usable audio on the TV, a Mac or PC can produce a private timing profile. The optional `scripts/subtitle-anchors.py` helper takes 16 kHz mono PCM excerpts on standard input and uses an installed Vosk model for the subtitle language. Combine its JSON lines from several points in the film, especially on both sides of an edit.

`cargo run --locked --bin subtitle-profile -- identity.json anchors.jsonl` outputs the profile. The identity file contains `video` and `subtitle` SHA-256 fingerprints in unpadded standard Base64, `duration` in video seconds, and an empty `sections` array. Hash the exact playback URL and the decoded UTF-8 subtitle text. Pass the resulting JSON as `ORBIS_SUBTITLE_PROFILES_JSON` when packaging privately. SIERUS verifies the video and subtitle fingerprints and playback duration, then saves the matched profile in its encrypted library for future playback.

With a trusted SRT from the same cut, the optional desktop command below uses [FFsubsync](https://github.com/smacke/ffsubsync) for speed and [ALASS](https://github.com/kaegi/alass) for edit boundaries. Install both programs separately on the computer and put `ffsubsync` and `alass-cli` on its PATH. Tested with FFsubsync 0.5.1 and alass-cli 2.0.0.

```sh
cargo run --locked --bin subtitle-profile -- --tools identity.json reference.srt original.srt
```

Use the same identity format as above, with the subtitle fingerprint of the original file. Each local track must have 80–6,000 ordered lines spanning at least 15 minutes. The command passes temporary timestamps with placeholder text to each executable. It only outputs a private profile if the estimates share a common offset on at least one section and the reference supports every section. Both executables stay off the TV. No background connection to the computer is required.

## Contributing

Use [GitHub Issues](https://github.com/dedmen7/webos-iptv-rs/issues) for bugs and feature requests. For a playback issue, include your SIERUS version, platform, device model, source type, and steps to reproduce. Use a demo source or redact credentials and provider URLs from logs and screenshots.

SIERUS is licensed under [Apache 2.0](LICENSE).
