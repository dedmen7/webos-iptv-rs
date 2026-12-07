use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WatchProfile {
    #[default]
    Together,
    Tom,
    Partner,
}

impl WatchProfile {
    pub(crate) const ALL: [Self; 3] = [Self::Together, Self::Tom, Self::Partner];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Together => "together",
            Self::Tom => "tom",
            Self::Partner => "partner",
        }
    }

    pub(crate) fn source(self, source: &str) -> Cow<'_, str> {
        match self {
            Self::Together => Cow::Borrowed(source),
            _ => Cow::Owned(format!("{source}.{}", self.id())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_profile_keeps_existing_keys_and_personal_profiles_are_isolated() {
        let scopes = WatchProfile::ALL.map(|profile| profile.source("1234"));
        assert_eq!(scopes, ["1234", "1234.tom", "1234.partner"]);
        assert_eq!(WatchProfile::default(), WatchProfile::Together);
        assert_eq!(
            serde_json::from_str::<WatchProfile>("\"tom\"").unwrap(),
            WatchProfile::Tom
        );
    }
}
