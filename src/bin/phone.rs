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
