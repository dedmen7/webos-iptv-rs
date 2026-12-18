//! Read track metadata and subtitle timing from bounded Matroska ranges.
pub(crate) mod mux;
pub(crate) mod versions;

const SEGMENT: u64 = 0x18538067;
const SEEK_HEAD: u64 = 0x114d9b74;
const TRACKS: u64 = 0x1654ae6b;
const INFO: u64 = 0x1549a966;
const CUES: u64 = 0x1c53bb6b;
const CLUSTER: u64 = 0x1f43b675;
pub(crate) const MAX_INDEX: u64 = 3 * 1024 * 1024;
const MAX_STAMPS: usize = 6000;

pub(crate) struct Index {
    pub(crate) start: u64,
    pub(crate) size: u64,
    scale: u64,
    tracks: Vec<u64>,
}

fn uint(bytes: &[u8]) -> Option<u64> {
    if !(1..=8).contains(&bytes.len()) {
        return None;
    }
    Some(bytes.iter().fold(0, |v, b| (v << 8) | u64::from(*b)))
}

fn vint(bytes: &mut &[u8], id: bool) -> Option<u64> {
    let width = bytes.first()?.leading_zeros() as usize + 1;
    let value = uint(bytes.get(..width)?)?;
    *bytes = &bytes[width..];
    Some(if id {
        value
    } else {
        value & ((1 << (7 * width)) - 1)
    })
}

fn element<'a>(bytes: &mut &'a [u8]) -> Option<(u64, &'a [u8])> {
    let id = vint(bytes, true)?;
    let len = usize::try_from(vint(bytes, false)?).ok()?;
    let (body, next) = bytes.split_at_checked(len)?;
    *bytes = next;
    Some((id, body))
}

fn field(mut bytes: &[u8], id: u64) -> Option<&[u8]> {
    while let Some((tag, body)) = element(&mut bytes) {
        if tag == id {
            return Some(body);
        }
    }
    None
}

pub(crate) fn audio(bytes: &[u8]) -> Option<Vec<crate::audio::Track>> {
    let mut rest = bytes;
    if element(&mut rest)?.0 != 0x1a45dfa3 || vint(&mut rest, true)? != SEGMENT {
        return None;
    }
    vint(&mut rest, false)?;
    let mut entries = field(rest, TRACKS)?;
    let mut result = Vec::new();
    while !entries.is_empty() {
        let (tag, entry) = element(&mut entries)?;
        if tag != 0xae || field(entry, 0x83).and_then(uint) != Some(2) {
            continue;
        }
        let text = |id| {
            field(entry, id)
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(|s| {
                    s.trim_end_matches('\0')
                        .chars()
                        .take(100)
                        .collect::<String>()
                })
                .unwrap_or_default()
        };
        let flag = |id| field(entry, id).and_then(uint) == Some(1);
        if result.len() >= 64 {
            return None;
        }
        let mut track = crate::audio::Track {
            language: if field(entry, 0x22b59d).is_some() {
                text(0x22b59d)
            } else {
                text(0x22b59c)
            },
            label: text(0x536e),
            codec: text(0x86),
            channels: field(entry, 0xe1)
                .and_then(|a| field(a, 0x9f))
                .and_then(uint)
                .and_then(|n| n.try_into().ok())
                .unwrap_or_default(),
            commentary: flag(0x55af),
            described: flag(0x55ab),
        };
        track.normalize();
        // Matroska defaults an absent Language element to English. Never assume that for explicit und.
        if field(entry, 0x22b59d).is_none()
            && field(entry, 0x22b59c).is_none()
            && track.language.is_empty()
            && (track.label.is_empty()
                || track
                    .label
                    .to_lowercase()
                    .split_whitespace()
                    .any(|w| matches!(w, "english" | "inglés" | "ingles" | "engels")))
        {
            track.language = "en".into();
        }

        result.push(track);
    }
    Some(result)
}

fn subtitle_tracks(mut bytes: &[u8]) -> Option<Vec<u64>> {
    let mut english = Vec::new();
    let mut dutch = Vec::new();
    while !bytes.is_empty() {
        let (tag, track) = element(&mut bytes)?;
        if tag != 0xae || field(track, 0x83).and_then(uint) != Some(17) {
            continue;
        }
        let codec = field(track, 0x86)?;
        if !codec.starts_with(b"S_TEXT/") {
            continue;
        }
        let lang = field(track, 0x22b59d)
            .or_else(|| field(track, 0x22b59c))
            .unwrap_or(b"eng");
        let primary = lang.split(|b| *b == b'-').next()?;
        let target = match primary {
            b"eng" | b"en" => &mut english,
            b"dut" | b"nld" | b"nl" => &mut dutch,
            _ => continue,
        };
        if target.len() < 2 {
            target.push(uint(field(track, 0xd7)?)?);
        }
    }
    english.extend(dutch);
    (!english.is_empty()).then_some(english)
}

pub(crate) fn header(bytes: &[u8], size: Option<u64>) -> Option<Index> {
    let mut rest = bytes;
    if element(&mut rest)?.0 != 0x1a45dfa3 || vint(&mut rest, true)? != SEGMENT {
        return None;
    }
    let segment_size = vint(&mut rest, false)?;
    let base = (bytes.len() - rest.len()) as u64;
    let size = size.unwrap_or(base.checked_add(segment_size)?);
    let mut start = None;
    let mut tracks = None;
    let mut scale = 1_000_000;
    while let Some((tag, body)) = element(&mut rest) {
        match tag {
            SEEK_HEAD => {
                let mut entries = body;
                while !entries.is_empty() {
                    let (key, seek) = element(&mut entries)?;
                    if key == 0x4dbb && field(seek, 0x53ab).and_then(uint) == Some(CUES) {
                        start = base.checked_add(uint(field(seek, 0x53ac)?)?);
                    }
                }
            }
            INFO => {
                if let Some(value) = field(body, 0x2ad7b1) {
                    scale = uint(value)?;
                }
            }
            TRACKS => tracks = subtitle_tracks(body),
            CLUSTER => break,
            _ => {}
        }
    }
    let start = start?;
    if start >= size || scale == 0 {
        return None;
    }
    Some(Index {
        start,
        size,
        scale,
        tracks: tracks?,
    })
}

impl Index {
    pub(crate) fn end(&self) -> u64 {
        (self.size - 1).min(self.start.saturating_add(MAX_INDEX - 1))
    }

    pub(crate) fn read(&self, mut bytes: &[u8]) -> Option<Vec<Vec<u32>>> {
        let (tag, mut points) = element(&mut bytes)?;
        if tag != CUES || points.len() as u64 > MAX_INDEX {
            return None;
        }
        let mut stamps = vec![Vec::<u32>::new(); self.tracks.len()];
        let mut count = 0;
        while !points.is_empty() {
            count += 1;
            if count > 120_000 {
                return None;
            }
            let (tag, mut point) = element(&mut points)?;
            if tag != 0xbb {
                continue;
            }
            let time = uint(field(point, 0xb3)?)?.checked_mul(self.scale)? / 1_000_000;
            let ms = u32::try_from(time).ok()?;
            while !point.is_empty() {
                let (tag, pos) = element(&mut point)?;
                if tag != 0xb7 {
                    continue;
                }
                let track = uint(field(pos, 0xf7)?)?;
                if let Some(i) = self.tracks.iter().position(|t| *t == track) {
                    let times = &mut stamps[i];
                    if times.len() >= MAX_STAMPS {
                        return None;
                    }
                    if times.last().is_none_or(|last| *last < ms) {
                        times.push(ms);
                    }
                }
            }
        }
        stamps.retain(|times| times.len() >= 80);
        (!stamps.is_empty()).then_some(stamps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(id: u64, fields: &[&[u8]]) -> Vec<u8> {
        let id_bytes = id.to_be_bytes();
        let data = fields.concat();
        let len = (data.len() as u32 | 0x10000000).to_be_bytes();
        [&id_bytes[(id.leading_zeros() / 8) as usize..], &len, &data].concat()
    }

    fn track(number: u8, lang: &[u8], kind: u8) -> Vec<u8> {
        tag(
            0xae,
            &[
                &tag(0xd7, &[&[number]]),
                &tag(0x83, &[&[kind]]),
                &tag(0x22b59c, &[lang]),
                &tag(0x86, &[b"S_TEXT/UTF8"]),
            ],
        )
    }

    fn meta() -> Vec<u8> {
        let seek = tag(
            0x4dbb,
            &[
                &tag(0x53ab, &[&(CUES as u32).to_be_bytes()]),
                &tag(0x53ac, &[&5_000_000_000u64.to_be_bytes()]),
            ],
        );
        let tracks = tag(
            TRACKS,
            &[
                &track(1, b"eng", 1),
                &track(7, b"nld", 17),
                &track(8, b"und", 17),
            ],
        );
        let info = tag(INFO, &[&tag(0x2ad7b1, &[&500_000u32.to_be_bytes()])]);
        [
            tag(0x1a45dfa3, &[]),
            tag(SEGMENT, &[&tag(SEEK_HEAD, &[&seek]), &info, &tracks]),
        ]
        .concat()
    }

    #[test]
    fn audio_does_not_require_a_subtitle_index_or_trust_track_names() {
        let entry = tag(
            0xae,
            &[
                &tag(0x83, &[&[2]]),
                &tag(0x22b59c, &[b"nld"]),
                &tag(0x22b59d, &[b"en-GB"]),
                &tag(0x536e, &[b"Track 1 DTS"]),
                &tag(0x86, &[b"A_AAC"]),
                &tag(0x55af, &[&[1]]),
                &tag(0xe1, &[&tag(0x9f, &[&[6]])]),
            ],
        );
        let data = [
            tag(0x1a45dfa3, &[]),
            tag(SEGMENT, &[&tag(TRACKS, &[&track(1, b"und", 1), &entry])]),
        ]
        .concat();
        assert!(header(&data, None).is_none());
        let tracks = audio(&data).unwrap();
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].commentary);
        assert_eq!(tracks[0].codec, "AAC");
        assert_eq!(tracks[0].channels, 6);
        assert_eq!(tracks[0].language, "en");
        assert!(audio(&data[..data.len() - 1]).is_none());
    }

    #[test]
    fn reads_wide_seek_positions_and_scaled_caption_times_only() {
        let bytes = meta();
        let index = header(&bytes, Some(6_000_000_000)).unwrap();
        assert_eq!(index.start, 5_000_000_016);
        assert_eq!(index.end() - index.start + 1, MAX_INDEX);
        let mut points = Vec::new();
        for t in 0..110u32 {
            let time = tag(0xb3, &[&(t * 8000).to_be_bytes()]);
            let tracks = [1u8, 7, 8].map(|id| tag(0xb7, &[&tag(0xf7, &[&[id]])]));
            points.extend(tag(0xbb, &[&time, &tracks.concat()]));
        }
        let blob = tag(CUES, &[&points]);
        let times = index.read(&blob).unwrap();
        assert_eq!(times.len(), 1);
        assert_eq!(times[0][91], 364000);
        assert_eq!(index.read(&blob[..blob.len() - 1]), None);
        assert_eq!(index.read(&[0; 12]), None);
    }

    #[test]
    fn rejects_missing_tracks_impossible_ranges_and_partial_headers() {
        let bytes = meta();
        for end in 0..bytes.len() {
            assert!(header(&bytes[..end], Some(6_000_000_000)).is_none());
        }
        assert!(header(&bytes, None).is_none());
        assert!(header(&bytes, Some(1234)).is_none());
        assert!(subtitle_tracks(&track(7, b"und", 17)).is_none());
        assert!(subtitle_tracks(&track(7, b"eng", 2)).is_none());
        assert!(header(&[0; 12], Some(77)).is_none());
    }
    #[test]
    fn checksum_before_seek_entries_does_not_hide_the_video_timeline() {
        let seek = tag(
            0x4dbb,
            &[
                &tag(0x53ab, &[&(CUES as u32).to_be_bytes()]),
                &tag(0x53ac, &[&5000_u32.to_be_bytes()]),
            ],
        );
        let build = |dolby: bool| {
            let video = tag(
                0xae,
                &[
                    &tag(0xd7, &[&[1]]),
                    &tag(0x83, &[&[1]]),
                    &tag(0x86, &[b"V_MPEGH/ISO/HEVC"]),
                    &tag(0x63a2, &[&[1; 24]]),
                    &tag(0x23e383, &[&20854166_u32.to_be_bytes()]),
                    &tag(
                        0xe0,
                        &[
                            &tag(
                                0xb0,
                                &[&(if dolby { 1920_u16 } else { 3840_u16 }).to_be_bytes()],
                            ),
                            &tag(0xba, &[&800_u16.to_be_bytes()]),
                        ],
                    ),
                ],
            );
            let audio = tag(
                0xae,
                &[
                    &tag(0xd7, &[&[2]]),
                    &tag(0x83, &[&[2]]),
                    &tag(0x86, &[if dolby { b"A_AC3" } else { b"A_AAC" }]),
                    &tag(
                        0xe1,
                        &[&tag(0x9f, &[&[6]]), &tag(0xb5, &[&48000_f64.to_be_bytes()])],
                    ),
                ],
            );
            let sub = tag(
                0xae,
                &[
                    &tag(0xd7, &[&[3]]),
                    &tag(0x83, &[&[17]]),
                    &tag(0x86, &[b"S_TEXT/UTF8"]),
                ],
            );
            let checksum = tag(0xbf, &[&[0; 4]]);
            let data = [
                tag(0x1a45dfa3, &[]),
                tag(
                    SEGMENT,
                    &[
                        &tag(SEEK_HEAD, &[&checksum, &seek]),
                        &tag(INFO, &[&tag(0x4489, &[&80000_f64.to_be_bytes()])]),
                        &tag(TRACKS, &[&video, &audio, &sub]),
                        &tag(0xec, &[&[0; 7000]]),
                    ],
                ),
            ]
            .concat();
            let mut media = versions::Media::parse(&data, None).unwrap();
            assert_eq!(super::audio(&data).unwrap(), media.audio);
            assert!(media.range().is_some());
            let mut entries = Vec::new();
            for i in 0..80_u32 {
                let ms = i * 1000 + if dolby { 0 } else { 43 };
                let entry = |id: u8| {
                    tag(
                        0xb7,
                        &[
                            &tag(0xf7, &[&[id]]),
                            &tag(0xf1, &[&(1000 + i * 10).to_be_bytes()]),
                        ],
                    )
                };
                entries.extend(tag(
                    0xbb,
                    &[&tag(0xb3, &[&ms.to_be_bytes()]), &entry(1), &entry(3)],
                ));
            }
            media.index(&tag(CUES, &[&entries])).unwrap();
            media
        };
        let mut options = [("1".into(), build(false)), ("2".into(), build(true))];
        let choice = crate::editions::select("key".into(), &options, 100, 3840).unwrap();
        assert_eq!(choice.picture, "1");
        assert_eq!(choice.pair.unwrap().delay, 43);
        options[1].1.format.duration += 500;
        assert!(
            crate::editions::select("key".into(), &options, 100, 3840)
                .unwrap()
                .pair
                .is_none()
        );
    }
}
