use crate::catalog::{Language, language};
use crate::stable_hash::StableHasher;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct Track {
    pub language: String,
    pub label: String,
    pub codec: String,
    pub channels: u8,
    pub commentary: bool,
    pub described: bool,
}

impl Track {
    pub fn normalize(&mut self) {
        let lang = self.language.split(['-', '_']).next().unwrap_or_default();
        let name = self.label.to_lowercase();
        let mut code = language(lang);
        if code == Language::Unspecified {
            code = language(name.split([' ', '/', '(', '[']).next().unwrap_or_default());
        }
        self.language = match code {
            Language::English => "en".into(),
            Language::Dutch => "nl".into(),
            Language::Other => match lang.to_ascii_lowercase().as_str() {
                "spa" => "es",
                "fra" | "fre" => "fr",
                "deu" | "ger" => "de",
                "ita" => "it",
                "por" => "pt",
                other => other,
            }
            .to_owned(),
            Language::Unspecified => String::new(),
        };
        self.commentary |= ["commentary", "commentaar", "commentaire", "kommentar"]
            .iter()
            .any(|label| name.contains(label));
        self.described |= [
            "description",
            "descriptive",
            "descriptie",
            "deskription",
            "visually impaired",
        ]
        .iter()
        .any(|label| name.contains(label))
            || name
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "ad");
        self.codec = match self.codec.to_ascii_uppercase().as_str() {
            "A_EAC3" | "EAC3" | "EC-3" | "E-AC-3" => "Dolby Digital Plus".into(),
            "A_AC3" | "AC3" | "AC-3" => "Dolby Digital".into(),
            "A_AAC" | "AAC" | "AAC-LC" => "AAC".into(),
            "A_DTS" => "DTS".into(),
            "A_OPUS" => "Opus".into(),
            "A_MPEG/L3" => "MP3".into(),
            value if value.starts_with("MP4A.40.") || value.starts_with("A_AAC/") => "AAC".into(),
            _ => self.codec.trim_start_matches("A_").to_owned(),
        };
    }

    fn rank(&self) -> (u8, u8) {
        // Prefer a 5.1 mix for TV playback when the source provides no reliable bitrate.
        let layout = match self.channels {
            6 => 4,
            7.. => 3,
            2.. => 2,
            1 => 1,
            _ => 0,
        };
        let codec = match self.codec.as_str() {
            "Dolby Digital Plus" => 3,
            "Dolby Digital" => 2,
            "AAC" => 1,
            _ => 0,
        };
        (layout, codec)
    }
}

pub(crate) fn merge(native: &mut [Track], file: &[Track]) -> bool {
    // A decoder can omit unsupported tracks. An index alone cannot identify them.
    if native.len() != file.len()
        || native.iter().zip(file).any(|(a, b)| {
            !a.language.is_empty() && !b.language.is_empty() && a.language != b.language
        })
    {
        return false;
    }
    for (track, info) in native.iter_mut().zip(file) {
        if track.language.is_empty() {
            track.language.clone_from(&info.language);
        }
        if track.codec.is_empty() {
            track.codec.clone_from(&info.codec);
        }
        if track.channels == 0 {
            track.channels = info.channels;
        }
        if track.label.is_empty() {
            track.label.clone_from(&info.label);
        }
        track.commentary |= info.commentary;
        track.described |= info.described;
    }
    true
}

pub(crate) fn preferred(tracks: &[Track], current: Option<usize>) -> Option<usize> {
    tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| track.language == "en" && !track.commentary && !track.described)
        .max_by_key(|(index, track)| {
            (
                track.rank(),
                Some(*index) == current,
                std::cmp::Reverse(*index),
            )
        })
        .map(|(index, _)| index)
}

pub(crate) fn identity(tracks: &[Track], index: usize) -> u64 {
    let mut hash = StableHasher::new();
    let track = &tracks[index];
    track.hash(&mut hash);
    let occurrence = tracks[..index]
        .iter()
        .filter(|other| *other == track)
        .count();
    hash.write_u32(occurrence as u32);
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(lang: &str, codec: &str, channels: u8, name: &str) -> Track {
        let mut t = Track {
            language: lang.into(),
            label: name.into(),
            codec: codec.into(),
            channels,
            ..Default::default()
        };
        t.normalize();
        t
    }

    #[test]
    fn favors_main_english_then_layout_and_codec() {
        let tracks = [
            track("eng", "A_AAC", 8, ""),
            track("en-US", "A_AAC", 6, ""),
            track("en", "A_EAC3", 6, "Director commentary"),
            track("en", "A_EAC3", 6, "English AD"),
            track("nld", "A_EAC3", 6, ""),
            track("eng", "AC-3", 6, ""),
            track("en", "EC-3", 6, ""),
        ];
        assert_eq!(preferred(&tracks[..5], Some(0)), Some(1));
        assert_eq!(preferred(&tracks[2..5], None), None);
        assert_eq!(preferred(&tracks, Some(1)), Some(6));
        assert_eq!(preferred(&tracks[..6], None), Some(5));
    }

    #[test]
    fn saved_mix_tracks_reordering_and_keeps_duplicates_distinct() {
        let mut tracks = [
            track("en", "A_AAC", 8, ""),
            track("eng", "A_AAC", 6, ""),
            track("en", "A_AAC", 6, ""),
        ];
        let saved = identity(&tracks, 1);
        assert_ne!(saved, identity(&tracks, 2));
        tracks.swap(0, 1);
        assert_eq!(identity(&tracks, 0), saved);
    }

    #[test]
    fn native_and_container_language_aliases_preserve_surround_metadata() {
        let header = [track("spa", "A_AC3", 6, ""), track("eng", "A_AC3", 6, "")];
        let mut native = [track("es", "", 0, ""), track("en", "", 0, "")];
        assert!(merge(&mut native, &header));
        assert_eq!(native[1].codec, "Dolby Digital");
        assert_eq!(native[1].channels, 6);
    }

    #[test]
    fn does_not_guess_language_from_mismatched_lists() {
        let info = [track("eng", "A_AAC", 6, ""), track("nld", "A_AAC", 2, "")];
        let mut tracks = [track("nl", "", 0, ""), Track::default()];
        merge(&mut tracks, &info);
        assert_eq!(tracks[0].channels, 0);
        merge(&mut tracks[1..], &info);
        assert_eq!(tracks[1], Track::default());
    }
}
