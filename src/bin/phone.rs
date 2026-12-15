// The phone page runs on a private HTTP address where SubtleCrypto is unavailable.
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn seal(key: &str, data: &str) -> Option<String> {
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
    if data.len() > 8192 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(&B64.decode(key).ok()?).ok()?;
    let mut nonce = [0; 12];
    web_sys::window()?
        .crypto()
        .ok()?
        .get_random_values_with_u8_array(&mut nonce)
        .ok()?;
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), data.as_bytes())
        .ok()?;
    Some(B64.encode([nonce.as_slice(), &sealed].concat()))
}

fn main() {}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn read_pair(width: usize, height: usize, pixels: &[u8]) -> Option<String> {
    if !(64..=1280).contains(&width)
        || !(64..=1280).contains(&height)
        || width * height != pixels.len()
    {
        return None;
    }
    let mut reader = quircs::Quirc::default();
    let mut codes = reader
        .identify(width, height, pixels)
        .flatten()
        .filter_map(|code| code.decode().ok());
    let data = codes.next()?.payload;
    if data.len() > 160 || codes.next().is_some() {
        return None;
    }
    let ticket = String::from_utf8(data).ok()?;
    ticket.starts_with("SIERUS-TV1 ").then_some(ticket)
}
