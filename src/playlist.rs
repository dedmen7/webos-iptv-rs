use crate::{
    catalog::{Archive, Item, Kind, http_url, radio_category, radio_extension, radio_flag},
    stable_hash::StableHasher,
};
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use url::Url;

pub fn parse(input: &str, base: &Url) -> Vec<Item> {
    let mut output = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = None;
    let mut pending_group = None;
    let mut archive_defaults = None;
    for line in input.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.starts_with("#EXTM3U") {
            archive_defaults = archive(&attributes(line), None);
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            pending = Some(info);
            pending_group = None;
        } else if let Some(group) = line.strip_prefix("#EXTGRP:") {
            let group = group.trim();
            if !group.is_empty() {
                pending_group = Some(group);
            }
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(info) = pending.take()
        {
            let extgrp = pending_group.take();
            if let Ok(url) = base.join(line)
                && matches!(url.scheme(), "http" | "https")
                && let Some(mut item) = entry(info, extgrp, archive_defaults.as_ref(), base, &url)
                && seen.insert(url.to_string())
            {
                item.stream = url.to_string();
                let mut hash = StableHasher::new();
                hash.write_text(&item.stream);
                item.id = format!("m3u-{:016x}", hash.finish());
                output.push(item);
            }
        }
    }
    output
}

pub fn guide_url(input: &str, base: &Url) -> Option<Url> {
    let header = input
        .lines()
        .find(|line| line.trim_start_matches('\u{feff}').starts_with("#EXTM3U"))?;
    let properties = attributes(header);
    ["url-tvg", "x-tvg-url", "tvg-url"]
        .iter()
        .filter_map(|key| properties.get(*key))
        .flat_map(|value| value.split(','))
        .find_map(|value| {
            http_url(value).or_else(|| {
                base.join(value.trim())
                    .ok()
                    .filter(|u| matches!(u.scheme(), "http" | "https"))
            })
        })
}

fn entry(
    info: &str,
    extgrp: Option<&str>,
    archive_defaults: Option<&Archive>,
    base: &Url,
    url: &Url,
) -> Option<Item> {
    let mut quoted = false;
    let separator = info.char_indices().find_map(|(index, ch)| {
        if ch == '"' {
            quoted = !quoted;
        }
        (ch == ',' && !quoted).then_some(index)
    })?;
    let attrs = attributes(&info[..separator]);
    let title = info[separator + 1..].trim();
    let title = if title.is_empty() {
        attrs.get("tvg-name").copied().unwrap_or_default()
    } else {
        title
    };
    if title.is_empty() {
        return None;
    }
    let category = attrs
        .get("group-title")
        .copied()
        .filter(|value| !value.is_empty())
        .or(extgrp)
        .unwrap_or_default();
    let is_radio = attrs.get("radio").map_or_else(
        || {
            radio_category(category)
                || url
                    .path()
                    .rsplit_once('.')
                    .is_some_and(|(_, extension)| radio_extension(extension))
        },
        |flag| radio_flag(flag),
    );
    let poster = attrs
        .get("tvg-logo")
        .copied()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| {
            http_url(value).or_else(|| {
                base.join(value)
                    .ok()
                    .filter(|resolved| matches!(resolved.scheme(), "http" | "https"))
            })
        })
        .map(String::from)
        .unwrap_or_default();
    Some(Item {
        title: title.to_owned(),
        kind: if is_radio { Kind::Radio } else { Kind::Live },
        epg_id: attrs.get("tvg-id").copied().unwrap_or_default().to_owned(),
        poster,
        category: category.to_owned(),
        archive: (!is_radio)
            .then(|| archive(&attrs, archive_defaults))
            .flatten(),
        ..Item::default()
    })
}

fn archive(attrs: &HashMap<String, &str>, inherited: Option<&Archive>) -> Option<Archive> {
    let mode = attrs
        .get("catchup")
        .or_else(|| attrs.get("catchup-type"))
        .copied();
    let template = attrs
        .get("catchup-source")
        .copied()
        .filter(|url| !url.is_empty());
    let days = attrs.get("catchup-days").and_then(|days| days.parse().ok());
    if days == Some(0)
        || matches!(attrs.get("catchup-enable"), Some(&"0"))
        || matches!(mode, Some("none" | "disabled" | "0"))
    {
        return None;
    }
    if mode.is_none() && template.is_none() {
        let mut archive = inherited.cloned()?;
        if let (
            Some(days),
            Archive::Template {
                days: retention, ..
            },
        ) = (days, &mut archive)
        {
            *retention = days;
        }
        return Some(archive);
    }
    template
        .filter(|_| matches!(mode, None | Some("default" | "append")))
        .map(|url| Archive::Template {
            days: days.unwrap_or(0),
            url: url.to_owned(),
            append: mode == Some("append"),
        })
}

fn attributes(mut text: &str) -> HashMap<String, &str> {
    let mut output = HashMap::new();
    while let Some((left, right)) = text.split_once('=') {
        let name = left
            .split_whitespace()
            .next_back()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut rest = right.trim_start();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let Some((value, after)) = quoted.split_once('"') else {
                break;
            };
            rest = after;
            value
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let value = &rest[..end];
            rest = &rest[end..];
            value
        };
        if !name.is_empty() {
            output.insert(name, value);
        }
        text = rest;
    }
    output
}
