use crate::catalog::Genre;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Plan {
    pub night: bool,
    pub bedtime: u32,
    pub minutes: u32,
    day: u32,
    spent: u32,
}

impl Plan {
    pub fn blocked(&self, date: u32, hour: u32) -> bool {
        (self.bedtime > 0 && (hour >= self.bedtime || hour < 7))
            || (self.minutes > 0 && self.day == date && self.spent >= self.minutes * 60)
    }

    pub fn add(&mut self, date: u32, seconds: u32) {
        if self.day != date {
            self.day = date;
            self.spent = 0;
        }
        self.spent = self.spent.saturating_add(seconds);
    }
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Year {
    pub seconds: u32,
    pub films: BTreeSet<u64>,
    pub shows: BTreeSet<u64>,
    pub genres: BTreeMap<Genre, u32>,
}

impl Year {
    pub fn add(&mut self, id: u64, show: bool, genres: &[Genre], seconds: u32) {
        self.seconds = self.seconds.saturating_add(seconds);
        let titles = if show {
            &mut self.shows
        } else {
            &mut self.films
        };
        if titles.len() < 2048 {
            titles.insert(id);
        }
        for genre in genres {
            let time = self.genres.entry(*genre).or_default();
            *time = time.saturating_add(seconds);
        }
    }
}

#[derive(Default)]
pub(crate) struct Meter(Option<(i64, f64)>);

impl Meter {
    pub fn observe(&mut self, now: i64, position: Option<f64>) -> u32 {
        let previous = std::mem::replace(&mut self.0, position.map(|pos| (now, pos)));
        let (Some((before, last)), Some(pos)) = (previous, position) else {
            return 0;
        };
        let elapsed = now.saturating_sub(before);
        if !(1..=8).contains(&elapsed) || !(0.05..=elapsed as f64 * 2.5).contains(&(pos - last)) {
            return 0;
        }
        elapsed as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bedtime_and_daily_budget_are_independent_across_midnight() {
        let mut plan = Plan {
            bedtime: 20,
            minutes: 30,
            ..Plan::default()
        };
        assert!(!plan.blocked(1, 19));
        assert!(plan.blocked(1, 20));
        assert!(plan.blocked(2, 6));
        plan.add(2, 1799);
        assert!(!plan.blocked(2, 7));
        plan.add(2, 1);
        assert!(plan.blocked(2, 10));
        assert!(!plan.blocked(3, 10));
        plan.add(3, 1);
        assert!(!plan.blocked(3, 10));
    }
    #[test]
    fn only_active_wall_time_counts_across_seeks_stalls_and_suspend() {
        let mut m = Meter::default();
        for (now, pos, credit) in [
            (0, Some(50.), 0),
            (1, Some(51.), 1),
            (2, Some(41.), 0),
            (3, Some(60.), 0),
            (4, Some(60.), 0),
            (5, None, 0),
            (6, Some(61.), 0),
            (8, Some(65.), 2),
            (90, Some(66.), 0),
        ] {
            assert_eq!(m.observe(now, pos), credit);
        }
    }
    #[test]
    fn a_rewatch_and_another_episode_only_increase_minutes() {
        let mut year = Year::default();
        for _ in 0..2 {
            year.add(1, true, &[Genre::Comedy], 30);
            year.add(1, false, &[Genre::Action], 60);
        }
        assert_eq!(
            (year.shows.len(), year.films.len(), year.seconds),
            (1, 1, 180)
        );
        assert_eq!(year.genres[&Genre::Action], 120);
    }
}
