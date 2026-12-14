# Orbis IPTV

![Orbis IPTV for LG webOS, with a preview of the movie library](docs/orbis-banner.png)

[![GitHub release](https://img.shields.io/github/v/release/dedmen7/webos-iptv-rs?label=Download)](https://github.com/dedmen7/webos-iptv-rs/releases/latest)
[![Build checks](https://github.com/dedmen7/webos-iptv-rs/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/dedmen7/webos-iptv-rs/actions/workflows/check.yml)
[![Apache 2.0 license](https://img.shields.io/badge/License-Apache--2.0-a2f2cd)](LICENSE)

Orbis is an open-source IPTV player for **LG webOS 5.0 and later**. Its Rust/WebAssembly core handles the catalog, search, program guide, and subtitle matching. Playback uses the TV’s media engine. Add your own M3U playlist or Xtream account to get started.

[Download the `.ipk`](https://github.com/dedmen7/webos-iptv-rs/releases/latest) · [Install on your TV](#install-on-an-lg-tv) · [Home Assistant](#home-assistant) · [Build from source](#build-from-source)

## What you can do

- Browse live TV, radio, movies, and series with your remote. Search movies and series by title, genre, or year, or combine them. Each source, profile, and section has its own recent searches.
- Move **Up** or **Down** past the edge of a movie or series grid to continue on the next page in the closest available column. **Page Up** and **Page Down** also work in the grid and both program guides.
- Press **0** during live TV to switch between the last two channels. Press **Down** for playback controls and **Up** for the quick guide.
- Open a quick program guide during live TV and see what is on now and next when guide data is available.
- Orbis remembers how quickly each live channel starts on your TV. After you watch another feed of the same station, Orbis can reuse it if it starts faster, matches the station and guide ID, and delivers at least the same measured resolution. The startup channel list also saves the matching feeds, so opening a channel can use the faster stream while the full list loads.
- Resume movies and episodes, mark titles as watched, and save movies and series to My List.
- Orbis automatically chooses subtitles for movies and episodes. It prefers Dutch or English CC tracks that come with the video and searches configured subtitle providers for a compatible version when needed. On compatible streams it can check the video file hash with OpenSubtitles.
- Resize subtitles to **100%, 120%, or 150%** and adjust their timing in half-second steps. When the stream exposes audio, Orbis can correct timing in sections where repeated audio comparisons agree. It remembers your size, subtitle selection, and timing corrections.
- Hide the playback controls with **Back**, even while paused. Press **OK** to show them again.

<details>
<summary>See the subtitle controls</summary>

![Orbis subtitle menu with timing controls and three text sizes, shown with synthetic demo media](docs/orbis-subtitles.png)

</details>

Orbis follows the TV language for English, Dutch, German, and French. Sources and viewing progress are stored on the TV. Orbis contacts the configured media and subtitle providers directly.

## Install on an LG TV

1. Download the `.ipk` from [GitHub Releases](https://github.com/dedmen7/webos-iptv-rs/releases/latest).
2. Enable Developer Mode and pair your TV with a computer on the same network. Follow [LG’s Developer Mode guide](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app).
3. Install the `.ipk` with the LG webOS CLI. In the commands below, replace `lg-tv` with the name you paired and use the filename you downloaded.

   ```sh
   ares-install --device lg-tv ./com.dedmen7.orbisiptv_0.1.62_all.ipk
   ares-launch --device lg-tv com.dedmen7.orbisiptv
   ```

4. Open **Orbis IPTV**, choose **M3U link** or **Xtream account**, enter your provider details, and select **Save**.

The release also includes an installation guide in English, Dutch, German, and French. Developer Mode sessions expire. Extend the session in the LG Developer Mode app to keep using sideloaded apps. Compatibility can vary by TV model and stream codec.

## Home Assistant

Orbis builds from **0.1.66** can report playback type to Home Assistant. Use it to dim your lights during movies and restore normal lighting for live TV. The [setup guide](docs/home-assistant.md) includes the version requirements and a YAML example.

## Build from source

```sh
rustup toolchain install 1.96.0 --profile minimal
rustup toolchain install nightly-2026-11-26 --profile minimal \
  --component rust-src --target wasm32-unknown-unknown
cargo +1.96.0 install wasm-bindgen-cli --version 0.2.130 --locked
npm install -g esbuild @webos-tools/cli
cargo +1.96.0 run --locked --bin package
```

The package is written to `target/package/`. Pass `-- --web-only` to build the web bundle in `dist/`.

### Local subtitle analysis

For streams that do not expose usable audio on the TV, a Mac or PC can produce a private timing profile. The optional `scripts/subtitle-anchors.py` helper takes 16 kHz mono PCM excerpts on standard input and uses an installed Vosk model for the subtitle language. Combine its JSON lines from several points in the film, especially on both sides of an edit.

`cargo run --locked --bin subtitle-profile -- identity.json anchors.jsonl` outputs the profile. The identity file contains `video` and `subtitle` SHA-256 fingerprints in unpadded standard Base64, `duration` in video seconds, and an empty `sections` array. Hash the exact playback URL and the decoded UTF-8 subtitle text. Pass the resulting JSON as `ORBIS_SUBTITLE_PROFILES_JSON` when packaging privately. Orbis verifies the video and subtitle fingerprints and playback duration, then saves the matched profile in its encrypted library for future playback.

## Contributing

Use [GitHub Issues](https://github.com/dedmen7/webos-iptv-rs/issues) for bugs and feature requests. For a playback issue, include your Orbis and webOS versions, TV model, source type, and steps to reproduce. Use a demo source or redact credentials and provider URLs from logs and screenshots.

Orbis is licensed under [Apache 2.0](LICENSE).
