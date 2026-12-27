use chrono::{NaiveDateTime, TimeZone, Utc};
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Programme {
    #[serde(rename = "@channel")]
    pub channel: String,
    #[serde(
        rename = "@catchup-id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub catchup_id: String,
    #[serde(rename = "@start")]
    pub start: String,
    #[serde(rename = "@stop", default)]
    pub stop: String,
    #[serde(default)]
    pub title: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub category: Vec<String>,
    #[serde(rename = "desc", default)]
    pub description: Vec<String>,
    #[serde(default)]
    pub start_unix: i64,
    #[serde(default)]
    pub stop_unix: i64,
}

impl Programme {
    pub fn sports(&self) -> bool {
        self.category
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.name()))
            .any(|text| {
                let folded = crate::catalog::fold(text);
                ["formule 1", "formula 1", "formel 1", "formula one"]
                    .iter()
                    .any(|name| folded.contains(name))
                    || folded.split(|c: char| !c.is_alphanumeric()).any(|s| {
                        matches!(
                            s,
                            "sport"
                                | "sports"
                                | "sporten"
                                | "voetbal"
                                | "football"
                                | "fußball"
                                | "fussball"
                                | "soccer"
                                | "wielrennen"
                                | "cycling"
                                | "cyclisme"
                                | "tennis"
                                | "hockey"
                                | "basketball"
                                | "basketbal"
                                | "volleyball"
                                | "volleybal"
                                | "darts"
                                | "motogp"
                                | "rugby"
                                | "f1"
                                | "handbal"
                                | "mma"
                                | "golf"
                                | "eredivisie"
                                | "atletiek"
                                | "schaatsen"
                        )
                    })
            })
    }

    pub fn name(&self) -> &str {
        self.title.first().map_or("", String::as_str)
    }
}

pub fn parse(input: &str, from: i64, until: i64) -> Result<Vec<Programme>, quick_xml::Error> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(true);
    let mut output = Vec::new();
    loop {
        let before = reader.buffer_position() as usize;
        match reader.read_event()? {
            Event::Start(start) if start.name().as_ref() == "programme" => {
                let mut raw_start = None;
                let mut raw_stop = None;
                for attribute in start.attributes().flatten() {
                    match attribute.key.as_ref() {
                        "start" => {
                            raw_start = attribute
                                .normalized_value(quick_xml::XmlVersion::default())
                                .ok();
                        }
                        "stop" => {
                            raw_stop = attribute
                                .normalized_value(quick_xml::XmlVersion::default())
                                .ok();
                        }
                        _ => {}
                    }
                }
                let start_unix = raw_start.as_deref().and_then(unix_time);
                let stop_unix = start_unix.map(|start_time| {
                    raw_stop
                        .as_deref()
                        .and_then(unix_time)
                        .unwrap_or(start_time + 3600)
                });
                reader.read_to_end(start.name())?;
                let (Some(start_unix), Some(stop_unix)) = (start_unix, stop_unix) else {
                    continue;
                };
                if stop_unix < from || start_unix > until {
                    continue;
                }
                let after = reader.buffer_position() as usize;
                if let Some(fragment) = input.get(before..after)
                    && let Ok(mut programme) = quick_xml::de::from_str::<Programme>(fragment)
                {
                    programme.start_unix = start_unix;
                    programme.stop_unix = stop_unix;
                    output.push(programme);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    output.sort_by_key(|programme| programme.start_unix);
    Ok(output)
}

pub fn unix_time(time: &str) -> Option<i64> {
    let time = time.trim();
    for format in [
        "%Y%m%d%H%M%S %z",
        "%Y%m%d%H%M%S%z",
        "%Y%m%d%H%M %z",
        "%Y%m%d%H%M%z",
    ] {
        if let Ok(date) = chrono::DateTime::parse_from_str(time, format) {
            return Some(date.timestamp());
        }
    }
    let utc = time
        .strip_suffix('Z')
        .or_else(|| time.strip_suffix('z'))
        .map_or(time, str::trim_end);
    for format in ["%Y%m%d%H%M%S", "%Y%m%d%H%M"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(utc, format) {
            return Some(Utc.from_utc_datetime(&parsed).timestamp());
        }
    }
    None
}

pub fn now_and_next(
    programmes: &[Programme],
    now: i64,
) -> (Option<&Programme>, Option<&Programme>) {
    let boundary = programmes.partition_point(|programme| programme.start_unix <= now);
    let current = programmes[..boundary]
        .iter()
        .rev()
        .find(|programme| programme.stop_unix > now);
    (current, programmes.get(boundary))
}

pub fn gzip_deflate_payload(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 0x08 {
        return None;
    }
    let flags = bytes[3];
    let mut offset = 10;
    let end = bytes.len() - 8;
    if flags & 0x04 != 0 {
        let extra_len = usize::from(u16::from_le_bytes([
            *bytes.get(offset)?,
            *bytes.get(offset + 1)?,
        ]));
        offset = offset.checked_add(2)?.checked_add(extra_len)?;
    }
    if flags & 0x08 != 0 {
        let nul = bytes.get(offset..end)?.iter().position(|&b| b == 0)?;
        offset = offset.checked_add(nul + 1)?;
    }
    if flags & 0x10 != 0 {
        let nul = bytes.get(offset..end)?.iter().position(|&b| b == 0)?;
        offset = offset.checked_add(nul + 1)?;
    }
    if flags & 0x02 != 0 {
        offset = offset.checked_add(2)?;
    }
    (offset <= end).then(|| &bytes[offset..end])
}

pub fn overlap(programme: &Programme, window: std::ops::Range<i64>) -> Option<(f64, f64)> {
    let start = programme.start_unix.max(window.start);
    let end = programme.stop_unix.min(window.end);
    if end <= start {
        return None;
    }
    let duration = (window.end - window.start) as f64;
    Some((
        (start - window.start) as f64 / duration,
        (end - start) as f64 / duration,
    ))
}
