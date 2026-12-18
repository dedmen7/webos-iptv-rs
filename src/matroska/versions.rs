use super::{CUES, INFO, MAX_INDEX, SEEK_HEAD, SEGMENT, TRACKS, element, field, uint, vint};
use crate::audio::{Track, preferred};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Map {
    pub track: u8,
    pub points: Vec<(u32, u64)>,
    pub end: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Format {
    pub width: u16,
    pub height: u16,
    pub duration: u32,
    pub frame_ns: u32,
    pub hevc: bool,
    pub config: Vec<u8>,
}

#[derive(Clone, Default)]
pub(crate) struct Media {
    pub format: Format,
    pub map: Map,
    pub audio: Vec<Track>,
    pub dolby: Option<u8>,
    pub kbps: u16,
    pub has_text: bool,
    base: u64,
    subtitle: Vec<u64>,
    lines: Vec<Vec<u32>>,
}

fn real(bytes: &[u8]) -> Option<f64> {
    match bytes.len() {
        4 => Some(f32::from_be_bytes(bytes.try_into().ok()?) as f64),
        8 => Some(f64::from_be_bytes(bytes.try_into().ok()?)),
        _ => None,
    }
}

impl Media {
    pub fn parse(header: &[u8], length: Option<u64>) -> Option<Self> {
        let mut rest = header;
        let mut audio = super::audio(rest)?;
        if element(&mut rest)?.0 != 0x1a45dfa3 || vint(&mut rest, true)? != SEGMENT {
            return None;
        }
        let len = vint(&mut rest, false)?;
        let base = (header.len() - rest.len()) as u64;
        let size = length.unwrap_or(base.checked_add(len)?);
        if size != base.checked_add(len)? || size > 1 << 40 {
            return None;
        }
        let info = field(rest, INFO)?;
        if field(info, 0x2ad7b1).and_then(uint).unwrap_or(1_000_000) != 1_000_000 {
            return None;
        }
        let duration = real(field(info, 0x4489)?)?.round() as u32;
        if !(30_000..=24 * 3600 * 1000).contains(&duration) {
            return None;
        }
        let mut format = Format {
            duration,
            ..Default::default()
        };
        let mut map = Map {
            size,
            ..Default::default()
        };
        if let Some(mut seek) = field(rest, SEEK_HEAD) {
            while let Some((id, s)) = element(&mut seek) {
                if id == 0x4dbb && field(s, 0x53ab).and_then(uint) == Some(CUES) {
                    map.end = base.checked_add(uint(field(s, 0x53ac)?)?)?;
                }
            }
        }
        let mut tracks = field(rest, TRACKS)?;
        let has_text = super::subtitle_tracks(tracks).is_some();
        let mut sound = Vec::new();
        let mut subtitle = vec![];
        while !tracks.is_empty() {
            let (id, t) = element(&mut tracks)?;
            if id != 0xae {
                continue;
            }
            let number = uint(field(t, 0xd7)?)?;
            let codec = field(t, 0x86)?;
            let lang = field(t, 0x22b59d).or_else(|| field(t, 0x22b59c));
            let en = matches!(
                lang.unwrap_or(b"eng").split(|c| *c == b'-').next()?,
                b"eng" | b"en"
            );
            match uint(field(t, 0x83)?)? {
                1 => {
                    if map.track != 0 {
                        return None;
                    }
                    map.track = number.try_into().ok()?;
                    let video = field(t, 0xe0)?;
                    format.width = uint(field(video, 0xb0)?)?.try_into().ok()?;
                    format.height = uint(field(video, 0xba)?)?.try_into().ok()?;
                    if matches!(codec, b"V_MPEGH/ISO/HEVC" | b"V_MPEG4/ISO/AVC")
                        && field(t, 0x6d80).is_none()
                        && let Some(data) =
                            field(t, 0x63a2).filter(|b| (7..=8192).contains(&b.len()) && b[0] == 1)
                    {
                        format.config = data.to_vec();
                        format.hevc = codec == b"V_MPEGH/ISO/HEVC";
                        format.frame_ns = field(t, 0x23e383)
                            .and_then(uint)
                            .and_then(|n| n.try_into().ok())
                            .unwrap_or_default();
                    }
                }
                2 => {
                    let track = audio.get_mut(sound.len())?;
                    let ac3 = codec == b"A_AC3"
                        && track.channels == 6
                        && field(t, 0x6d80).is_none()
                        && field(t, 0xb9).and_then(uint) != Some(0)
                        && field(t, 0xe1).and_then(|a| field(a, 0xb5)).and_then(real)
                            == Some(48000.);
                    sound.push(ac3.then_some(number).and_then(|n| u8::try_from(n).ok()));
                }
                17 if en
                    && subtitle.len() < 4
                    && matches!(codec, b"S_HDMV/PGS" | b"S_TEXT/UTF8" | b"S_TEXT/ASS") =>
                {
                    subtitle.push(number)
                }
                _ => {}
            }
        }
        if map.track == 0
            || format.width == 0
            || format.height == 0
            || format.width > 8192
            || format.height > 4320
        {
            return None;
        }
        let dolby = preferred(&audio, None).and_then(|i| sound[i]);
        let kbps = dolby
            .and_then(|id| super::mux::detect_rate(header, id))
            .unwrap_or_default();
        Some(Self {
            format,
            map,
            audio,
            dolby,
            kbps,
            has_text,
            base,
            subtitle,
            lines: Vec::new(),
        })
    }

    pub fn range(&self) -> Option<(u64, u64)> {
        let start = self.map.end;
        (start > self.base && start < self.map.size)
            .then(|| (start, (self.map.size - 1).min(start + MAX_INDEX - 1)))
    }

    pub fn index(&mut self, mut bytes: &[u8]) -> Option<()> {
        let (tag, mut entries) = element(&mut bytes)?;
        if tag != CUES || bytes.len() > MAX_INDEX as usize {
            return None;
        }
        let mut lines = vec![Vec::new(); self.subtitle.len()];
        let mut points = Vec::new();
        while !entries.is_empty() {
            let (id, mut row) = element(&mut entries)?;
            if id != 0xbb {
                continue;
            }
            let time = u32::try_from(uint(field(row, 0xb3)?)?).ok()?;
            if time > self.format.duration + 1000 {
                return None;
            }
            while !row.is_empty() {
                let (tag, p) = element(&mut row)?;
                if tag != 0xb7 {
                    continue;
                }
                let track = uint(field(p, 0xf7)?)?;
                if track == self.map.track as u64 {
                    let start = self.base.checked_add(uint(field(p, 0xf1)?)?)?;
                    if start >= self.map.end || points.len() >= 16000 {
                        return None;
                    }
                    if points.last().is_some_and(|&(_, last)| last == start) {
                        continue;
                    }
                    if points
                        .last()
                        .is_some_and(|&(t, last)| time <= t || start < last || time - t > 18000)
                    {
                        return None;
                    }
                    points.push((time, start));
                } else if let Some(i) = self.subtitle.iter().position(|&n| n == track)
                    && lines[i].len() < 16000
                    && lines[i].last().is_none_or(|&t| time > t)
                {
                    lines[i].push(time);
                }
            }
        }
        if points.len() < 5
            || points.first()?.0 > 200
            || points.last()?.0 + 18000 < self.format.duration
        {
            return None;
        }
        self.lines = lines;
        self.map.points = points;
        Some(())
    }

    pub fn score(&self) -> Option<(u32, u8, u16)> {
        let t = self.audio.get(preferred(&self.audio, None)?)?;
        let sound = match (t.channels, t.codec.as_str()) {
            (6, "Dolby Digital Plus") => 6,
            (6, "Dolby Digital") => 5,
            (6, _) => 4,
            (6.., _) => 3,
            (2.., _) => 2,
            _ => 1,
        };
        let res = match self.format.width {
            3200.. => 4,
            1800.. => 3,
            1200.. => 2,
            _ => 1,
        };
        Some((res, sound, self.kbps))
    }

    pub fn sync(&self, other: &Self) -> Option<i32> {
        if self.format.duration.abs_diff(other.format.duration) > 250
            || other.dolby.is_none()
            || self.map.points.is_empty()
            || other.map.points.is_empty()
            || self.format.config.is_empty()
            || !(15_000_000..=50_000_000).contains(&self.format.frame_ns)
        {
            return None;
        }
        let delay = self.map.points.first()?.0 as i32 - other.map.points.first()?.0 as i32;
        if delay.abs() > 120 {
            return None;
        }
        for v in &self.lines {
            for a in &other.lines {
                if aligned(v, a, self.format.duration, delay) {
                    return Some(delay);
                }
            }
        }
        None
    }
}

// Compare distinct dialogue cues throughout the cut. Equal runtimes alone are insufficient.
fn aligned(v: &[u32], a: &[u32], duration: u32, delay: i32) -> bool {
    if duration == 0 || v.len().min(a.len()) < 60 {
        return false;
    }
    let mut matched = [0; 8];
    let mut counts = [0; 8];
    let mut residuals = Vec::new();
    let mut j = 0;
    for &at in a {
        let slot = (at as u64 * 8 / duration as u64).min(7) as usize;
        counts[slot] += 1;
        let expected = at as i64 + delay as i64;
        while j < v.len() && (v[j] as i64) < expected - 95 {
            j += 1
        }
        if j == v.len() {
            continue;
        }
        let mut k = j;
        while k + 1 < v.len() && (v[k + 1] as i64 - expected).abs() < (v[k] as i64 - expected).abs()
        {
            k += 1
        }
        let err = (v[k] as i64 - expected).abs();
        if err <= 95 {
            matched[slot] += 1;
            residuals.push(err);
            j = k + 1;
        }
    }
    if counts
        .iter()
        .zip(matched)
        .any(|(&n, m)| m < 3 || m * 100 < n * 78)
        || residuals.len() * 100 < a.len() * 88
    {
        return false;
    }
    let mid = residuals.len() / 2;
    *residuals.select_nth_unstable(mid).1 <= 30
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_the_whole_cut_instead_of_trusting_runtime() {
        let a = (0..800).map(|i| i * 1000).collect::<Vec<_>>();
        let mut v = a.iter().map(|n| n + 43).collect::<Vec<_>>();
        assert!(aligned(&v, &a, 800000, 43));
        for n in &mut v[500..541] {
            *n += 350
        }
        assert!(!aligned(&v, &a, 800000, 43));
        assert!(!aligned(&v[..550], &a, 800000, 43));
        assert!(!aligned(&a, &a, 800000, 91));
    }
}
