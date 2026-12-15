pub mod catalog;
pub mod guide;
#[cfg(any(target_arch = "wasm32", test))]
mod json_array;
#[cfg(any(target_arch = "wasm32", test))]
mod live_feeds;
#[cfg(any(target_arch = "wasm32", test))]
mod live_routes;
#[cfg(any(target_arch = "wasm32", test))]
mod movie_discovery;
#[cfg(any(target_arch = "wasm32", test))]
mod pairing;
pub mod playlist;
pub mod series;
#[cfg(any(target_arch = "wasm32", test))]
mod source_import;
pub(crate) mod stable_hash;
pub mod subtitles;
pub mod sync;
#[cfg(any(target_arch = "wasm32", test))]
mod watch_profile;

#[cfg(target_arch = "wasm32")]
mod web;
