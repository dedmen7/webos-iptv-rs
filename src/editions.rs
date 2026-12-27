use crate::matroska::versions::{Format, Map, Media};
use crate::{
    catalog::{Item, Kind, fold},
    movie_discovery,
};
use serde::{Deserialize, Serialize};

pub(crate) fn name(item: &Item) -> String {
    let raw = item.title.trim();
    let raw = raw
        .split_once(" - ")
        .filter(|(p, _)| p.len() <= 4 && p.bytes().all(|c| c.is_ascii_uppercase()))
        .map_or(raw, |(_, s)| s);
    let year = movie_discovery::release(item).map(|d| format!("({})", d.year));
    let raw = year
        .as_deref()
        .and_then(|year| raw.split_once(year))
        .filter(|(_, end)| {
            !end.to_lowercase().contains("extended") && !end.to_lowercase().contains("cut")
        })
        .map_or(raw, |(s, _)| s);
    let folded = fold(&movie_discovery::lookup_title(&raw.replace(" 1:", ":")));
    let words: Vec<_> = folded.split_whitespace().collect();
    words
        .iter()
        .filter(|w| {
            !matches!(
                **w,
                "4k" | "hd" | "uhd" | "fhd" | "1080p" | "720p" | "2160p" | "hdr" | "hdr10"
            )
        })
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn same(a: &Item, b: &Item) -> bool {
    if a.kind != b.kind
        || a.id == b.id
        || !matches!(a.kind, Kind::Movie | Kind::Series)
        || crate::audience::restricted(b)
        || b.id.is_empty()
        || !b.id.bytes().all(|c| c.is_ascii_digit())
        || !b.stream.is_empty()
    {
        return false;
    }
    let year = |item: &Item| movie_discovery::release(item).map(|d| d.year);
    let conflicts = |item: &Item| {
        let title_year = item.title.match_indices('(').rev().find_map(|(i, _)| {
            let digits = item.title.get(i + 1..i + 5)?;
            let n = digits.parse::<i32>().ok()?;
            (item.title.as_bytes().get(i + 5) == Some(&b')') && (1880..=2100).contains(&n))
                .then_some(n)
        });
        title_year.zip(year(item)).is_some_and(|(x, y)| x != y)
    };
    if conflicts(a) || conflicts(b) {
        return false;
    }
    let identified = !a.imdb.is_empty() && !b.imdb.is_empty();
    if identified && a.imdb != b.imdb || year(a).zip(year(b)).is_some_and(|(x, y)| x != y) {
        return false;
    }
    let left = name(a);
    !left.is_empty() && left == name(b) && (identified || year(a).is_some() && year(a) == year(b))
}

pub(crate) fn same_episode(item: &Item, other: &Item) -> bool {
    item.kind == Kind::Episode
        && other.kind == Kind::Episode
        && item.season == other.season
        && item.episode > 0
        && item.episode == other.episode
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pair {
    pub picture: Map,
    pub sound: Map,
    pub format: Format,
    pub delay: i32,
    pub donor: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Backup {
    pub loses_text: bool,
    #[serde(default)]
    pub format: String,
    pub id: String,
    pub tracks: Vec<crate::audio::Track>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Selection {
    #[serde(default)]
    pub format: String,
    pub backups: Vec<Backup>,
    pub key: String,
    pub picture: String,
    pub pair: Option<Pair>,
    pub tracks: Vec<crate::audio::Track>,
    pub until: i64,
    pub loses_text: bool,
}

impl Selection {
    pub fn preserve_captions(&mut self) -> bool {
        if self.loses_text
            && let Some(safe) = self.backups.iter().find(|b| !b.loses_text)
        {
            self.prefer(&safe.id.clone());
        }
        self.backups.retain(|b| !b.loses_text);
        !self.loses_text
    }

    pub fn prefer(&mut self, id: &str) -> bool {
        if self.picture == id {
            return true;
        }
        let Some(index) = self.backups.iter().position(|b| b.id == id) else {
            return false;
        };
        let next = self.backups.remove(index);
        self.backups.insert(
            0,
            Backup {
                loses_text: std::mem::replace(&mut self.loses_text, next.loses_text),
                format: std::mem::replace(&mut self.format, next.format),
                id: std::mem::replace(&mut self.picture, next.id),
                tracks: std::mem::replace(&mut self.tracks, next.tracks),
            },
        );
        self.pair = None;
        true
    }
}

fn family(media: &Media) -> String {
    let v = &media.format;
    let audio = crate::audio::preferred(&media.audio, None).and_then(|i| media.audio.get(i));
    format!(
        "{}-{}-{}-{}",
        v.width,
        if v.hevc { "HEVC" } else { "AVC" },
        audio.map_or("", |t| t.codec.as_str()),
        audio.map_or(0, |t| t.channels)
    )
}

pub(crate) fn select(
    key: String,
    entries: &[(String, Media)],
    until: i64,
    max_width: u32,
) -> Option<Selection> {
    let (_, original) = entries.first()?;
    let mut ranked = entries
        .iter()
        .filter(|(_, media)| {
            u32::from(media.format.width) <= max_width
                && media.format.duration.abs_diff(original.format.duration) <= 250
        })
        .filter_map(|(id, media)| Some((media.score()?, id == &entries[0].0, id, media)))
        .collect::<Vec<_>>();
    ranked.sort_by_key(|&(score, selected, _, _)| std::cmp::Reverse((score, selected)));
    let &(score, _, picture, video) = ranked.first()?;
    let backups = ranked
        .iter()
        .skip(1)
        .filter(|(_, _, id, media)| {
            *id != picture && media.format.duration.abs_diff(video.format.duration) <= 250
        })
        .take(2)
        .map(|&(_, _, id, media)| Backup {
            id: id.clone(),
            tracks: media.audio.clone(),
            loses_text: (original.has_text || video.has_text) && !media.has_text,
            format: family(media),
        })
        .collect();
    let pair = if score.1 < 5 {
        entries
            .iter()
            .filter(|(id, _)| id != picture)
            .filter_map(|(id, other)| {
                let delay = video.sync(other)?;
                Some((other.kbps, id, other, delay))
            })
            .max_by_key(|p| p.0)
            .and_then(|(_, id, audio, delay)| {
                let mut sound = audio.map.clone();
                sound.track = audio.dolby?;
                Some(Pair {
                    picture: video.map.clone(),
                    sound,
                    format: video.format.clone(),
                    delay,
                    donor: id.clone(),
                })
            })
    } else {
        None
    };
    Some(Selection {
        backups,
        key,
        picture: picture.clone(),
        pair,
        tracks: video.audio.clone(),
        format: family(video),
        loses_text: original.has_text && !video.has_text,
        until,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_episode_required_even_when_a_series_has_another_copy() {
        let item = Item {
            kind: Kind::Episode,
            season: 2,
            episode: 3,
            ..Default::default()
        };
        let mut candidate = item.clone();
        assert!(same_episode(&item, &candidate));
        candidate.season = 1;
        assert!(!same_episode(&item, &candidate));
        candidate.season = 2;
        candidate.episode = 4;
        assert!(!same_episode(&item, &candidate));
        candidate.episode = 0;
        assert!(!same_episode(&candidate, &candidate));
    }

    #[test]
    fn selects_one_complete_version_and_keeps_cuts_and_languages_separate() {
        let media = |width, codec: &str| {
            let mut media = Media::default();
            media.format.width = width;
            media.format.duration = 90000;
            media.audio.push(crate::audio::Track {
                language: "en".into(),
                channels: 6,
                codec: codec.into(),
                ..Default::default()
            });
            media
        };
        let mut files = vec![
            ("1".into(), media(3840, "AAC")),
            ("2".into(), media(1920, "Dolby Digital")),
            ("3".into(), media(3840, "Dolby Digital")),
        ];
        let choose = |files: &[_]| select("test".into(), files, 1000, 3840).unwrap();
        assert_eq!(choose(&files).picture, "3");
        let mut with_text = files.clone();
        with_text[0].1.has_text = true;
        with_text[2].1.has_text = true;
        let mut rated = choose(&with_text);
        assert!(rated.prefer("2"));
        assert!(rated.loses_text);
        assert!(rated.preserve_captions());
        assert_eq!(rated.picture, "3");
        assert!(rated.backups.iter().all(|b| b.id != "2"));
        assert!(rated.prefer("1"));
        let hd = select("test".into(), &files, 1000, 1920).unwrap();
        assert_eq!(hd.picture, "2");
        assert!(hd.backups.is_empty());
        files[2].1.format.duration += 1500;
        assert_eq!(choose(&files).picture, "1");
        assert!(choose(&files).pair.is_none());
        files[0].1.audio[0].commentary = true;
        assert_eq!(choose(&files).picture, "2");
        files[1].1.audio[0].language = "l2".into();
        assert!(select("test".into(), &files, 1000, 3840).is_none());
    }

    #[test]
    fn exact_english_surround_beats_a_wider_mix_with_a_newer_codec() {
        let version = |channels, codec: &str| {
            let mut media = Media::default();
            media.format.width = 3840;
            media.format.duration = 90000;
            media.audio.push(crate::audio::Track {
                language: "en".into(),
                channels,
                codec: codec.into(),
                ..Default::default()
            });
            media
        };
        let entries = [
            ("10".into(), version(8, "Dolby Digital Plus")),
            ("11".into(), version(6, "Dolby Digital")),
        ];
        let mut result = select("key".into(), &entries, 1000, 3840).unwrap();
        assert_eq!(result.picture, "11");
        assert_eq!(result.backups[0].id, "10");
        assert!(result.pair.is_none());
        assert!(!result.prefer("999"));
        assert!(result.prefer("10"));
        assert_eq!(result.tracks[0].channels, 8);
        assert_eq!(result.backups[0].id, "11");
        assert_eq!(result.backups[0].tracks[0].channels, 6);
    }

    #[test]
    fn exact_cut_year_and_identity() {
        let a = Item {
            id: "1".into(),
            title: "EN - Four Blue 1: Over The Hill 4K (2016) PERFORMER".into(),
            ..Default::default()
        };
        let mut b = Item {
            id: "2".into(),
            title: "LAT - Four Blue Over The Hill (2016)".into(),
            ..Default::default()
        };
        assert!(same(&a, &b));
        for other in [
            "Four Blue Over The Hill (2018)",
            "Four Blue Over The Hill Extended (2016)",
            "Four Blue 2 Over The Hill (2016)",
        ] {
            b.title = other.into();
            assert!(!same(&a, &b));
        }
    }
}
