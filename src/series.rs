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
    pub fn following_episode<'a>(&self, episodes: &'a [Item]) -> Option<&'a Item> {
        if self.episode == 0 {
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
            return self.following_episode(episodes);
        }
        episodes.get(self.matched_index(episodes)? + usize::from(self.finished))
    }
}

pub fn near_episode_end(position: f64, duration: f64) -> bool {
    duration.is_finite()
        && duration > 0.
        && position >= duration * 0.9
        && position <= duration
        && duration - position <= 300.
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
            progress.target(&episodes).map(|item| item.id.as_str()),
            Some("next")
        );
        progress.finished = false;
        assert_eq!(progress.target(&episodes).unwrap().id, "alternate");
        assert_eq!(progress.following_episode(&episodes).unwrap().id, "next");
    }

    #[test]
    fn episode_alerts_preserve_the_end_of_an_unfinished_episode() {
        assert!(near_episode_end(3_540., 3_600.));
        assert!(!near_episode_end(3_245., 3_600.));
        assert!(!near_episode_end(120., 300.));
        assert!(!near_episode_end(0., 0.));
        assert!(!near_episode_end(3_610., 3_600.));
    }
}
