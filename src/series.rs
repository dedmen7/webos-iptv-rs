use crate::catalog::Item;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub struct SeriesProgress {
    pub series: Item,
    pub episode_id: String,
    pub season: u32,
    pub episode: u32,
    pub finished: bool,
}

impl SeriesProgress {
    fn first_newer_episode<'a>(&self, episodes: &'a [Item]) -> Option<&'a Item> {
        if !self.finished || self.episode == 0 {
            return None;
        }
        let saved = episodes
            .iter()
            .find(|item| item.id == self.episode_id && item.episode != 0)
            .map_or((self.season, self.episode), |item| {
                (item.season, item.episode)
            });
        episodes
            .iter()
            .filter(|item| {
                item.episode != 0
                    && !item.id.is_empty()
                    && item.id != self.episode_id
                    && (item.season, item.episode) > saved
            })
            .min_by_key(|item| (item.season, item.episode))
    }

    pub fn matched_episode<'a>(&self, episodes: &'a [Item]) -> Option<&'a Item> {
        self.matched_index(episodes)
            .and_then(|index| episodes.get(index))
    }

    fn matched_index(&self, episodes: &[Item]) -> Option<usize> {
        let saved_number = (self.season, self.episode);
        episodes
            .iter()
            .position(|item| item.id == self.episode_id)
            .or_else(|| {
                if self.episode == 0 {
                    return None;
                }
                let mut matches = episodes
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| (item.season, item.episode) == saved_number);
                let (index, _) = matches.next()?;
                matches.next().is_none().then_some(index)
            })
    }

    pub fn target<'a>(&self, episodes: &'a [Item]) -> Option<&'a Item> {
        if self.finished && self.episode != 0 {
            return self.first_newer_episode(episodes);
        }
        episodes.get(self.matched_index(episodes)? + usize::from(self.finished))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_release_skips_editions_of_the_last_episode_and_finds_the_next_season() {
        let mut progress = SeriesProgress {
            series: Item::default(),
            episode_id: "old".into(),
            season: 1,
            episode: 3,
            finished: true,
        };
        let episode = |id: &str, season, episode| Item {
            id: id.into(),
            season,
            episode,
            ..Item::default()
        };
        let episodes = [
            episode("alternate", 1, 3),
            episode("invalid", 2, 0),
            episode("later", 2, 2),
            episode("next", 2, 1),
        ];
        assert_eq!(
            progress
                .first_newer_episode(&episodes)
                .map(|item| item.id.as_str()),
            Some("next")
        );
        progress.finished = false;
        assert!(progress.first_newer_episode(&episodes).is_none());
    }
}
