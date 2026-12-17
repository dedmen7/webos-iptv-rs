use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use unicode_normalization::UnicodeNormalization;

#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize,
)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum WatchProfile {
    #[default]
    Together,
    Tom,
    Partner,
    Local(u32),
}

impl From<WatchProfile> for String {
    fn from(profile: WatchProfile) -> Self {
        match profile {
            WatchProfile::Together => "together".into(),
            WatchProfile::Tom => "tom".into(),
            WatchProfile::Partner => "partner".into(),
            WatchProfile::Local(id) => format!("local-{id}"),
        }
    }
}

impl TryFrom<String> for WatchProfile {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "together" => Ok(Self::Together),
            "tom" => Ok(Self::Tom),
            "partner" => Ok(Self::Partner),
            id => id
                .strip_prefix("local-")
                .and_then(|number| number.parse::<u32>().ok())
                .map(Self::Local)
                .filter(|&profile| String::from(profile) == id)
                .ok_or("Unknown viewer"),
        }
    }
}

impl WatchProfile {
    pub(crate) fn source(self, source: &str) -> Cow<'_, str> {
        match self {
            Self::Together => Cow::Borrowed(source),
            _ => Cow::Owned(format!("{source}.{}", String::from(self))),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Viewers {
    legacy: bool,
    names: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    labels: BTreeMap<WatchProfile, String>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum AddProfileError {
    Invalid,
    Duplicate,
    LimitReached,
}

impl Viewers {
    // Older installations used three built-in IDs, even before selecting a personal profile.
    pub(crate) fn legacy() -> Self {
        Self {
            legacy: true,
            ..Self::default()
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = WatchProfile> + '_ {
        std::iter::once(WatchProfile::Together)
            .chain(
                [WatchProfile::Tom, WatchProfile::Partner]
                    .into_iter()
                    .filter(|_| self.legacy),
            )
            .chain(self.names.keys().copied().map(WatchProfile::Local))
    }

    pub(crate) fn name(&self, profile: WatchProfile) -> Option<&str> {
        match profile {
            WatchProfile::Local(id) => self.names.get(&id),
            _ => self.labels.get(&profile),
        }
        .map(String::as_str)
    }

    const MAX_PROFILES: usize = 5;

    pub(crate) fn valid_for_transfer(&self, active: WatchProfile) -> bool {
        // Old installations may have more viewers than can be added in the current UI.
        const MAX_IMPORTED_VIEWERS: usize = 256;
        self.iter().count() <= MAX_IMPORTED_VIEWERS
            && self.iter().any(|id| id == active)
            && !self.names.contains_key(&0)
            && !self.names.contains_key(&u32::MAX)
            && self.labels.keys().all(|id| {
                !matches!(id, WatchProfile::Local(_)) && self.iter().any(|other| other == *id)
            })
            && self.iter().all(|id| {
                self.name(id).is_none_or(|name| {
                    self.validate(name, Some(id))
                        .is_ok_and(|clean| clean == name)
                })
            })
    }

    pub(crate) fn is_full(&self) -> bool {
        // The dedicated Kids tile occupies one place even before the first approval.
        self.iter().count() + 1 >= Self::MAX_PROFILES
    }

    pub(crate) fn kids_name(name: &str) -> bool {
        matches!(
            name.trim().to_ascii_lowercase().as_str(),
            "kinderen" | "kids" | "kinder" | "enfants"
        )
    }

    fn validate(
        &self,
        input: &str,
        editing: Option<WatchProfile>,
    ) -> Result<String, AddProfileError> {
        let name: String = input
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .nfc()
            .collect();
        let visible = name.chars().any(|c| {
            !c.is_whitespace()
                && !unicode_normalization::char::is_combining_mark(c)
                && !matches!(
                    c,
                    '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
                )
        });
        let forbidden = input.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        });
        if !visible || name.chars().count() > 20 || forbidden {
            return Err(AddProfileError::Invalid);
        }
        let key = name.to_lowercase();
        let duplicate = self.iter().filter(|&id| Some(id) != editing).any(|id| {
            if let Some(name) = self.name(id) {
                return name.to_lowercase() == key;
            }
            match id {
                WatchProfile::Together => {
                    ["samen", "together", "zusammen", "ensemble"].contains(&key.as_str())
                }
                WatchProfile::Tom => key == "tom",
                WatchProfile::Partner => {
                    ["vriendin", "partner", "partnerin", "partenaire"].contains(&key.as_str())
                }
                WatchProfile::Local(_) => false,
            }
        });
        if duplicate {
            return Err(AddProfileError::Duplicate);
        }
        Ok(name)
    }

    pub(crate) fn rename(
        &mut self,
        profile: WatchProfile,
        input: &str,
    ) -> Result<(), AddProfileError> {
        if !self.iter().any(|id| id == profile) {
            return Err(AddProfileError::Invalid);
        }
        let name = self.validate(input, Some(profile))?;
        if Self::kids_name(&name) {
            return Err(AddProfileError::Duplicate);
        }
        match profile {
            WatchProfile::Local(id) => self.names.insert(id, name),
            _ => self.labels.insert(profile, name),
        };
        Ok(())
    }

    pub(crate) fn add(&mut self, input: &str) -> Result<WatchProfile, AddProfileError> {
        let name = self.validate(input, None)?;
        if Self::kids_name(&name) {
            return Err(AddProfileError::Duplicate);
        }
        if self.is_full() {
            return Err(AddProfileError::LimitReached);
        }
        let id = self
            .names
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(AddProfileError::Invalid)?;
        self.names.insert(id, name);
        Ok(WatchProfile::Local(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_profile_keeps_existing_keys_and_personal_profiles_are_isolated() {
        let scopes = Viewers::legacy()
            .iter()
            .map(|profile| profile.source("1234"))
            .collect::<Vec<_>>();
        assert_eq!(scopes, ["1234", "1234.tom", "1234.partner"]);
        assert_eq!(WatchProfile::default(), WatchProfile::Together);
        assert_eq!(
            serde_json::from_str::<WatchProfile>("\"tom\"").unwrap(),
            WatchProfile::Tom
        );
    }

    #[test]
    fn local_profiles_round_trip_as_keys_without_using_names_for_storage() {
        let mut viewers = Viewers::default();
        assert_eq!(viewers.iter().collect::<Vec<_>>(), [WatchProfile::Together]);
        let first = viewers.add("  Test    One ").unwrap();
        let second = viewers.add("Test Two").unwrap();
        let saved = serde_json::to_string(&viewers).unwrap();
        let restored: Viewers = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.name(first), Some("Test One"));
        assert_eq!(
            restored.iter().collect::<Vec<_>>(),
            [WatchProfile::Together, first, second]
        );
        let prefs =
            std::collections::HashMap::from([(first, 1), (second, 2), (WatchProfile::Partner, 3)]);
        let encoded = serde_json::to_string(&prefs).unwrap();
        let decoded: std::collections::HashMap<WatchProfile, u32> =
            serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, prefs);
        assert_eq!(first.source("a"), "a.local-1");
        assert_ne!(first.source("a"), first.source("b"));
        assert_ne!(first.source("a"), second.source("a"));
    }

    #[test]
    fn child_profile_names_are_reserved_without_breaking_old_backups() {
        let mut viewers = Viewers::default();
        for name in [" Kids ", "KiNdeRen", "Kinder", "Enfants"] {
            assert_eq!(viewers.add(name), Err(AddProfileError::Duplicate));
            assert_eq!(
                viewers.rename(WatchProfile::Together, name),
                Err(AddProfileError::Duplicate)
            );
        }
        viewers.names.insert(1, "Kids".into());
        assert!(viewers.valid_for_transfer(WatchProfile::Local(1)));
    }

    #[test]
    fn five_viewers_include_kids_together_and_any_built_in_profiles() {
        for (mut viewers, available) in [(Viewers::default(), 3), (Viewers::legacy(), 1)] {
            for id in 1..=available {
                assert_eq!(
                    viewers.add(&format!("Viewer {id}")),
                    Ok(WatchProfile::Local(id))
                );
            }
            assert_eq!(viewers.iter().count(), 4);
            assert!(viewers.is_full());
            let saved = serde_json::to_string(&viewers).unwrap();
            let mut restored: Viewers = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored.add("Extra"), Err(AddProfileError::LimitReached));
            assert_eq!(serde_json::to_string(&restored).unwrap(), saved);
        }
    }

    #[test]
    fn renaming_is_allowed_at_the_limit_and_preserves_every_storage_key() {
        let mut viewers = Viewers::legacy();
        let first = viewers.add("One").unwrap();
        assert!(viewers.is_full());
        let ids = viewers.iter().collect::<Vec<_>>();
        assert_eq!(viewers.rename(first, "one"), Ok(()));
        assert_eq!(
            viewers.rename(first, " Partner "),
            Err(AddProfileError::Duplicate)
        );
        assert_eq!(
            viewers.rename(WatchProfile::Tom, ""),
            Err(AddProfileError::Invalid)
        );
        assert_eq!(
            viewers.rename(WatchProfile::Local(55), "New"),
            Err(AddProfileError::Invalid)
        );
        viewers.rename(WatchProfile::Together, "Group").unwrap();
        viewers.rename(WatchProfile::Partner, "Test").unwrap();
        viewers.rename(first, "Partner").unwrap();
        let restored: Viewers =
            serde_json::from_slice(&serde_json::to_vec(&viewers).unwrap()).unwrap();
        assert_eq!(restored.iter().collect::<Vec<_>>(), ids);
        assert!(restored.valid_for_transfer(first));
        assert!(!restored.valid_for_transfer(WatchProfile::Local(55)));
        assert_eq!(restored.name(WatchProfile::Together), Some("Group"));
        assert_eq!(restored.name(WatchProfile::Partner), Some("Test"));
        assert_eq!(restored.name(first), Some("Partner"));
        assert_eq!(first.source("a"), "a.local-1");
    }

    #[test]
    fn names_are_validated_before_allocating_an_id() {
        let mut viewers = Viewers::legacy();
        for name in [
            " ",
            "\u{200b}",
            "\u{2060}",
            "\u{2800}",
            "\u{fe0f}",
            "abcdefghijklmnopqrstu",
            "a\nb",
        ] {
            assert_eq!(viewers.add(name), Err(AddProfileError::Invalid));
        }
        viewers.add("Café").unwrap();
        for name in ["  CAFE\u{301} ", "ToGeThEr", "Partner", " TOM "] {
            assert_eq!(viewers.add(name), Err(AddProfileError::Duplicate));
        }
        assert_eq!(viewers.iter().count(), 4);
    }
}
