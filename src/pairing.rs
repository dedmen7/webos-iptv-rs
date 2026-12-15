use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

pub(crate) struct Pairing {
    private: StaticSecret,
    public: PublicKey,
}

pub(crate) struct Link {
    pub key: [u8; 16],
    pub code: String,
}

impl Pairing {
    pub fn new(seed: [u8; 32]) -> Self {
        let private = StaticSecret::from(seed);
        let public = PublicKey::from(&private);
        Self { private, public }
    }

    pub fn public_key(&self) -> String {
        B64.encode(self.public.as_bytes())
    }

    pub fn connect(self, peer: &str, sending: bool) -> Option<Link> {
        let bytes: [u8; 32] = B64.decode(peer).ok()?.try_into().ok()?;
        let remote = PublicKey::from(bytes);
        if remote == self.public {
            return None;
        }
        let shared = self.private.diffie_hellman(&remote);
        if !shared.was_contributory() {
            return None;
        }
        // Bind both roles into the displayed check and keep it separate from the encryption key.
        let (sender, recipient) = if sending {
            (self.public, remote)
        } else {
            (remote, self.public)
        };
        let hkdf = Hkdf::<Sha256>::new(Some(b"SIERUS TV transfer v1"), shared.as_bytes());
        let mut output = [0; 21];
        hkdf.expand_multi_info(&[sender.as_bytes(), recipient.as_bytes()], &mut output)
            .ok()?;
        let key = output[..16].try_into().ok()?;
        let code = format!(
            "{:02X}{:02X}{:X} {:X}{:02X}{:02X}",
            output[16],
            output[17],
            output[18] >> 4,
            output[18] & 15,
            output[19],
            output[20]
        );
        Some(Link { key, code })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_pair_in_opposite_roles_agrees() {
        let a = || Pairing::new([1; 32]);
        let b = || Pairing::new([2; 32]);
        let sent = a().connect(&b().public_key(), true).unwrap();
        let received = b().connect(&a().public_key(), false).unwrap();
        assert_eq!(sent.key, received.key);
        assert_eq!(sent.code, received.code);
        assert_eq!(sent.code.len(), 11);
        for other in [
            b().connect(&a().public_key(), true),
            a().connect(&Pairing::new([3; 32]).public_key(), true),
        ] {
            let other = other.unwrap();
            assert_ne!(other.key, sent.key);
            assert_ne!(other.code, sent.code);
        }
    }

    #[test]
    fn rejects_reflected_malformed_and_low_order_keys() {
        let a = || Pairing::new([1; 32]);
        for key in [
            a().public_key(),
            B64.encode([0; 32]),
            B64.encode([3; 31]),
            "!".into(),
        ] {
            assert!(a().connect(&key, true).is_none());
        }
    }
}
