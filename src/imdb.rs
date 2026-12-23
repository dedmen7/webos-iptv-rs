//! Local, personal IMDb ratings. Only the optional personal package contains data.
use crate::catalog::{Kind, fold};
use crate::stable_hash::StableHasher;
use std::hash::Hasher;

#[cfg(not(target_arch = "wasm32"))]
mod build;
#[cfg(not(target_arch = "wasm32"))]
pub use build::build_index;

pub const MIN_VOTES: u32 = 1_000;
const TITLE: u64 = 1 << 63;
const SERIES: u64 = 1 << 62;
const MAGIC: &[u8] = b"SIR2";
const DETAILS: usize = 14;
const RUNTIME_SHIFT: u32 = 17;

// ID keys reserve the low 16 bits for a year check. Title keys include kind and year in the hash.
fn id_key(kind: Kind, id: u32) -> u64 {
    let series = if kind == Kind::Series { SERIES } else { 0 };
    series | (u64::from(id) << 16)
}

fn title_key(kind: Kind, year: u16, title: &str) -> Option<u64> {
    let name = fold(title);
    if name.is_empty() || title == r"\N" {
        return None;
    }
    let mut hasher = StableHasher::new();
    hasher.write(&[u8::from(kind == Kind::Series)]);
    hasher.write(&year.to_le_bytes());
    hasher.write_text(&name);
    Some(TITLE | hasher.finish())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Score {
    pub(crate) id: u32,
    packed: u32,
    #[cfg(any(test, target_arch = "wasm32"))]
    details: [u8; DETAILS],
}

impl Score {
    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn minutes(&self) -> Option<u32> {
        let n = u32::from_le_bytes(self.details[..4].try_into().unwrap()) >> RUNTIME_SHIFT;
        (1..=600).contains(&n).then_some(n)
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn genres(&self) -> impl Iterator<Item = crate::catalog::Genre> {
        let mut mask =
            u32::from_le_bytes(self.details[..4].try_into().unwrap()) & ((1 << RUNTIME_SHIFT) - 1);
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let i = mask.trailing_zeros();
            mask &= mask - 1;
            crate::catalog::Genre::ALL.get(i as usize).copied()
        })
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn people(&self) -> impl Iterator<Item = (usize, u16)> + '_ {
        self.details[4..]
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .map(|(i, bytes)| (i, u16::from_le_bytes(*bytes)))
            .filter(|(_, id)| *id != 0)
    }

    fn valid(self) -> bool {
        self.id > 0 && (10..=100).contains(&self.tenths()) && self.votes() >= MIN_VOTES
    }

    pub(crate) fn tenths(self) -> u16 {
        (self.packed & 127) as u16
    }

    pub(crate) fn votes(self) -> u32 {
        self.packed >> 7
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
mod lookup {
    use super::*;
    use crate::{
        catalog::{Item, Language, language_tag},
        movie_discovery,
    };
    type Record = [u8; 12];

    fn key(record: &Record) -> u64 {
        u64::from_le_bytes(record[..8].try_into().unwrap())
    }

    fn payload(record: &Record) -> u32 {
        u32::from_le_bytes(record[8..].try_into().unwrap())
    }

    fn score(record: &Record) -> Score {
        Score {
            id: (key(record) >> 16) as u32,
            packed: payload(record),
            ..Score::default()
        }
    }

    pub(crate) struct Index {
        bytes: Vec<u8>,
        start: usize,
        end: usize,
    }

    impl Index {
        pub(crate) fn parse(bytes: Vec<u8>) -> Option<Self> {
            // The side table uses the same order as the ID records. Legacy indexes have no side table.
            let (start, count) = if let Some(data) = bytes.strip_prefix(MAGIC) {
                (
                    8,
                    u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize,
                )
            } else {
                bytes.strip_prefix(b"SIR1")?;
                (4, 0)
            };
            let end = bytes.len().checked_sub(count.checked_mul(DETAILS)?)?;
            let (rows, extra) = bytes.get(start..end)?.as_chunks::<12>();
            if rows.is_empty()
                || !extra.is_empty()
                || (start == 8
                    && (count == 0 || count != rows.partition_point(|r| key(r) & TITLE == 0)))
                || rows.windows(2).any(|p| key(&p[0]) >= key(&p[1]))
                || rows.iter().any(|r| {
                    if key(r) & TITLE == 0 {
                        !score(r).valid()
                    } else {
                        payload(r) == 0
                    }
                })
            {
                return None;
            }
            Some(Self { bytes, start, end })
        }

        pub(crate) fn lookup(&self, item: &Item) -> Option<Score> {
            if !matches!(item.kind, Kind::Movie | Kind::Series) {
                return None;
            }
            let mut year = None;
            let fields = [item.year.as_str(), item.release_date.as_str()];
            let title_years = item.title.match_indices('(').filter_map(|(i, _)| {
                let digits = item.title.get(i + 1..i + 5)?;
                (item.title.as_bytes().get(i + 5) == Some(&b')')).then_some(digits)
            });
            for date in fields.into_iter().chain(title_years) {
                if let Some(value) = movie_discovery::release_field(date.trim()) {
                    let parsed = value.year as u16;
                    if year.is_some_and(|y| y != parsed) {
                        return None;
                    }
                    year = Some(parsed);
                }
            }
            let raw = item.imdb.trim();
            let digits = raw.strip_prefix("tt").unwrap_or(raw);
            let rows = self.bytes[self.start..self.end].as_chunks::<12>().0;
            let id = if matches!(digits, "" | "0" | "N/A" | r"\N") {
                let wanted = fallback_key(item, year?)?;
                let pos = rows.binary_search_by_key(&wanted, key).ok()?;
                payload(&rows[pos])
            } else {
                if !crate::subtitles::valid_imdb(digits) {
                    return None;
                }
                digits.parse().ok()?
            };
            let base = id_key(item.kind, id);
            let pos = rows.partition_point(|r| key(r) < base);
            let record = rows.get(pos)?;
            let found = key(record);
            if found >> 16 != base >> 16 || year.is_some_and(|y| y != found as u16) {
                return None;
            }
            let mut found = score(record);
            if self.start == 8 {
                let offset = self.end + pos * DETAILS;
                found
                    .details
                    .copy_from_slice(&self.bytes[offset..offset + DETAILS]);
            }
            Some(found)
        }
    }

    fn fallback_key(item: &Item, year: u16) -> Option<u64> {
        let mut title = item.title.trim();
        if matches!(language_tag(title), Language::English | Language::Dutch) {
            if let Some((_, rest)) = title
                .split_once('|')
                .filter(|(tag, _)| !tag.trim().is_empty())
            {
                title = rest.trim();
            } else if title.starts_with('[')
                && let Some((_, rest)) = title.split_once(']')
            {
                title = rest.trim();
            }
        }
        let name = movie_discovery::lookup_title(title);
        title_key(item.kind, year, &name)
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) use lookup::Index;

#[cfg(target_arch = "wasm32")]
pub(crate) fn with_index<T>(read: impl FnOnce(Option<&Index>) -> T) -> T {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use wasm_bindgen::JsValue;
    thread_local! {
        static INDEX: Option<Index> = (|| {
            let window = web_sys::window()?;
            let key = JsValue::from_str("sierusPersonalRatings");
            let encoded = js_sys::Reflect::get(&window, &key).ok()?.as_string()?;
            let _ = js_sys::Reflect::delete_property(&window, &key);
            Index::parse(STANDARD.decode(encoded).ok()?)
        })();
    }
    INDEX.with(|index| read(index.as_ref()))
}
