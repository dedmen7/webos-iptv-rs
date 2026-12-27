pub(super) mod progress;

use super::{App, CONFIG_KEY, LIBRARY_KEY, Library, Settings, i18n::message, phone::random, vault};
use crate::catalog::http_url;
use aes_gcm::{
    Aes128Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::Deserialize;
use std::collections::HashSet;

const FORMAT: &str = "SIERUS1_";
const MAX_CLEAR: usize = 8 * 1024 * 1024;
pub(super) const MAX_FILE: usize = 2 * 1024 * 1024;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Deserialize)]
pub(super) struct Backup(pub(super) Settings, pub(super) Library);

fn display_code(key: [u8; 16]) -> String {
    let number = u128::from_be_bytes(key);
    let mut code = String::new();
    for index in (0..26).rev() {
        if matches!(index, 19 | 14 | 9 | 4) {
            code.push('-');
        }
        code.push(ALPHABET[((number >> (index * 5)) & 31) as usize] as char);
    }
    code
}

fn read_code(input: &str) -> Option<[u8; 16]> {
    let mut key = 0u128;
    let mut count = 0;
    for digit in input.bytes().filter(|byte| !matches!(byte, b' ' | b'-')) {
        let digit = match digit.to_ascii_uppercase() {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            other => other,
        };
        let value = ALPHABET.iter().position(|&entry| digit == entry)? as u128;
        key = key.checked_mul(32)?.checked_add(value)?;
        count += 1;
    }
    (count == 26).then(|| key.to_be_bytes())
}

fn prepare_sources(settings: &mut Settings) -> Option<()> {
    if !settings.viewers.valid_for_transfer(settings.watch_profile)
        || settings.next_source_id == u64::MAX
        || settings.sources.len() > 256
    {
        return None;
    }
    let mut ids = HashSet::new();
    for entry in &settings.sources {
        let source = &entry.source;
        if entry.id == 0
            || entry.id >= u64::MAX - 1
            || !ids.insert(entry.id)
            || (!entry.library_id.is_empty()
                && (entry.library_id.len() != 16
                    || !entry.library_id.bytes().all(|b| b.is_ascii_hexdigit())))
            || !source.configured()
            || (!source.server.is_empty()
                && (source.username.is_empty() || source.password.is_empty()))
            || [&source.server, &source.playlist, &source.guide]
                .iter()
                .any(|url| !url.is_empty() && http_url(url).is_none())
        {
            return None;
        }
    }
    settings.source = if settings.sources.is_empty() && settings.active_source.is_none() {
        Default::default()
    } else {
        settings.active_profile()?.source.clone()
    };
    Some(())
}

pub(super) enum PrepareError {
    TooLarge,
    Unavailable,
}

pub(super) fn export(state: &App) -> Result<(String, String), PrepareError> {
    let key = random::<16>().ok_or(PrepareError::Unavailable)?;
    Ok((seal(state, &key)?, display_code(key)))
}

pub(super) fn seal(state: &App, key: &[u8; 16]) -> Result<String, PrepareError> {
    let mut settings = state.settings.clone();
    prepare_sources(&mut settings).ok_or(PrepareError::Unavailable)?;
    settings.playback_webhook.clear();
    settings.alternate_audio = false;
    settings.opensubtitles.clear();
    settings.subdl.clear();
    settings.tmdb_token.clear();
    let clear =
        serde_json::to_vec(&(settings, &state.library)).map_err(|_| PrepareError::Unavailable)?;
    if clear.len() > MAX_CLEAR {
        return Err(PrepareError::TooLarge);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec(&clear, 1);
    drop(clear);
    let nonce = random::<12>().ok_or(PrepareError::Unavailable)?;
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| PrepareError::Unavailable)?;
    let sealed = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &compressed,
                aad: FORMAT.as_bytes(),
            },
        )
        .map_err(|_| PrepareError::Unavailable)?;
    let file = format!(
        "{FORMAT}{}",
        B64.encode([nonce.as_slice(), &sealed].concat())
    );
    (file.len() <= MAX_FILE)
        .then_some(file)
        .ok_or(PrepareError::TooLarge)
}

impl Backup {
    pub(super) fn open(file: &str, code: &str, target: &Settings) -> Option<Box<Self>> {
        Self::decrypt(file, &read_code(code)?, target)
    }

    pub(super) fn decrypt(file: &str, key: &[u8; 16], target: &Settings) -> Option<Box<Self>> {
        if file.len() > MAX_FILE {
            return None;
        }
        let data = B64.decode(file.strip_prefix(FORMAT)?).ok()?;
        let (nonce, payload) = data.split_at_checked(12)?;
        let cipher = Aes128Gcm::new_from_slice(key).ok()?;
        let compressed = cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: payload,
                    aad: FORMAT.as_bytes(),
                },
            )
            .ok()?;
        let clear =
            miniz_oxide::inflate::decompress_to_vec_with_limit(&compressed, MAX_CLEAR).ok()?;
        let mut backup: Box<Self> = serde_json::from_slice(&clear).ok()?;
        let settings = &mut backup.0;
        prepare_sources(settings)?;
        settings
            .playback_webhook
            .clone_from(&target.playback_webhook);
        settings.opensubtitles.clone_from(&target.opensubtitles);
        settings.subdl.clone_from(&target.subdl);
        settings.tmdb_token.clone_from(&target.tmdb_token);
        Some(backup)
    }

    pub(super) fn summary(&self) -> String {
        message(
            "{profiles} profielen · {sources} tv-bronnen",
            &[
                ("profiles", &self.0.viewers.iter().count().to_string()),
                ("sources", &self.0.sources.len().to_string()),
            ],
        )
    }

    pub(super) fn install(&self, recovery: bool) -> Option<()> {
        let storage = web_sys::window()?.local_storage().ok()??;
        let old_settings = storage.get_item(CONFIG_KEY).ok()?;
        // Never overwrite an unreadable library without preserving both original records.
        let archive = if recovery {
            let library = storage.get_item(LIBRARY_KEY).ok()??;
            let name = format!("iptv-rs.recovery.{}", B64.encode(random::<12>()?));
            if !vault::save(&name, &(&old_settings, library)) {
                return None;
            }
            Some(name)
        } else {
            None
        };
        let saved_settings = vault::save(CONFIG_KEY, &self.0);
        if saved_settings && vault::save(LIBRARY_KEY, &self.1) {
            return Some(());
        }
        if saved_settings {
            match old_settings {
                Some(old) => storage.set_item(CONFIG_KEY, &old).ok()?,
                None => storage.remove_item(CONFIG_KEY).ok()?,
            }
        }
        if let Some(name) = archive {
            let _ = storage.remove_item(&name);
        }
        None
    }
}
