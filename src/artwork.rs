// Check the compressed file before the browser allocates a decoded image or GPU texture.
#[derive(Clone, Copy)]
pub(crate) enum Artwork {
    Tile,
    Feature,
}

impl Artwork {
    pub(crate) fn max_bytes(self) -> usize {
        match self {
            Self::Tile => 256 * 1024,
            Self::Feature => 768 * 1024,
        }
    }

    pub(crate) fn verified_type(self, bytes: &[u8]) -> Option<&'static str> {
        if bytes.len() > self.max_bytes() {
            return None;
        }
        let (mime, width, height) = if bytes.starts_with(&[0xff, 0xd8]) {
            let (width, height) = jpeg_dimensions(bytes)?;
            ("image/jpeg", width, height)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            if memchr::memmem::find(bytes, b"acTL").is_some() {
                return None;
            }
            (
                "image/png",
                u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
                u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
            )
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
            let (width, height) = webp_dimensions(bytes)?;
            ("image/webp", width, height)
        } else {
            return None;
        };
        let (side, pixels) = match self {
            Self::Tile => (1024, 400_000),
            Self::Feature => (1920, 1_600_000),
        };
        (width > 0 && height > 0 && width <= side && height <= side && width * height <= pixels)
            .then_some(mime)
    }
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut data = bytes.get(2..)?;
    while let Some(&0xff) = data.first() {
        let marker = *data.get(1)?;
        if marker == 0xff {
            data = &data[1..];
            continue;
        }
        let length = usize::from(u16::from_be_bytes([*data.get(2)?, *data.get(3)?]));
        if length < 2 {
            return None;
        }
        match marker {
            0xc0..=0xc2 if length >= 8 => {
                let height = u16::from_be_bytes([*data.get(5)?, *data.get(6)?]);
                let width = u16::from_be_bytes([*data.get(7)?, *data.get(8)?]);
                return Some((width.into(), height.into()));
            }
            0xe0..=0xef | 0xfe | 0xdb | 0xc4 | 0xdd => data = data.get(2 + length..)?,
            _ => return None,
        }
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut data = bytes.get(12..)?;
    let mut canvas = None;
    loop {
        let code = data.get(..4)?;
        let len = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        let payload = data.get(8..)?.get(..len)?;
        let dimensions = match code {
            b"VP8 " if payload.get(3..6)? == [0x9d, 0x01, 0x2a] => {
                let w = u16::from_le_bytes([*payload.get(6)?, *payload.get(7)?]) & 0x3fff;
                let h = u16::from_le_bytes([*payload.get(8)?, *payload.get(9)?]) & 0x3fff;
                (u32::from(w), u32::from(h))
            }
            b"VP8L" if *payload.first()? == 0x2f => {
                let bits = u32::from_le_bytes(payload.get(1..5)?.try_into().ok()?);
                ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1)
            }
            b"VP8X" if len == 10 && payload[0] & 2 == 0 && canvas.is_none() => {
                let side =
                    |i| u32::from_le_bytes([payload[i], payload[i + 1], payload[i + 2], 0]) + 1;
                canvas = Some((side(4usize), side(7usize)));
                data = data.get(18..)?;
                continue;
            }
            b"ICCP" | b"ALPH" if canvas.is_some() => {
                data = data.get(8 + len + len % 2..)?;
                continue;
            }
            _ => return None,
        };
        return canvas
            .is_none_or(|size| size == dimensions)
            .then_some(dimensions);
    }
}

#[cfg(test)]
mod tests {
    use super::Artwork::{Feature, Tile};

    #[test]
    fn rejects_large_or_unbounded_art_before_decode() {
        let header = b"\xff\xd8\xff\xe1\x00\x05abc\xff\xc2\x00\x11\x08";
        for (height, width, tile, feature) in [
            (278u16, 185u16, true, true),
            (900, 600, false, true),
            (10000, 10000, false, false),
            (0, 128, false, false),
            (1, 2048, false, false),
        ] {
            let bytes = [
                header.as_slice(),
                &height.to_be_bytes(),
                &width.to_be_bytes(),
            ]
            .concat();
            assert_eq!(Tile.verified_type(&bytes).is_some(), tile);
            assert_eq!(Feature.verified_type(&bytes).is_some(), feature);
            for end in 0..bytes.len() {
                assert!(Feature.verified_type(&bytes[..end]).is_none());
            }
        }
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x80\0\0\0\x90".to_vec();
        assert_eq!(Tile.verified_type(&png), Some("image/png"));
        png.resize(Tile.max_bytes() + 1, 0);
        assert!(Tile.verified_type(&png).is_none());
        png[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(Feature.verified_type(&png).is_none());
        assert!(Tile.verified_type(b"<svg/>").is_none());
    }

    #[test]
    fn validates_static_webp_and_rejects_mismatched_frames() {
        let header = b"RIFF\0\0\0\0WEBP";
        let frame = b"VP8L\x05\0\0\0\x2f\x01\0\0\0";
        let extended = b"VP8X\x0a\0\0\0\0\0\0\0\x01\0\0\0\0\0";
        assert_eq!(
            Tile.verified_type(&[header.as_slice(), frame].concat()),
            Some("image/webp")
        );
        let mut bytes = [header.as_slice(), extended, frame].concat();
        assert_eq!(Tile.verified_type(&bytes), Some("image/webp"));
        bytes[24] = 2;
        assert!(Tile.verified_type(&bytes).is_none());
        bytes[24] = 1;
        bytes[20] = 2;
        assert!(Tile.verified_type(&bytes).is_none());
    }
}
