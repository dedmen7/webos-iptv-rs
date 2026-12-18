//! Remux a bounded sequence of Matroska blocks to timestamped ISO BMFF fragments.
//! No decoding, resampling, or second media clock.
use super::{field, uint, vint};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

fn ac3(frame: &[u8]) -> Option<(usize, u16, [u8; 3])> {
    let [11, 119, _, _, code, flags, mix, ..] = *frame else {
        return None;
    };
    if code >= 38 || flags >> 3 > 10 || mix >> 5 != 7 || mix & 1 == 0 {
        return None;
    }
    let rate = code / 2;
    let kbps = [
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
    ][rate as usize];
    let descriptor = ((flags as u32) << 14) | (15 << 10) | ((rate as u32) << 5);
    Some((
        kbps as usize * 4,
        kbps,
        [
            (descriptor >> 16) as u8,
            (descriptor >> 8) as u8,
            descriptor as u8,
        ],
    ))
}

pub(super) fn detect_rate(header: &[u8], track: u8) -> Option<u16> {
    for pos in memchr::memchr_iter(11, header) {
        if pos < 7 {
            continue;
        }
        let Some((len, kbps, _)) = ac3(&header[pos..]) else {
            continue;
        };
        for extra in [0, 1] {
            let p = pos - 4 - extra;
            if header[p] != 128 | track || !matches!(header[p - 3], 0xa3 | 0xa1) {
                continue;
            }
            let count = match (extra, header[p + 3] & 6) {
                (0, 0) => 1,
                (1, 4) => header[p + 4] as usize + 1,
                _ => continue,
            };
            let size = u16::from_be_bytes([header[p - 2], header[p - 1]]) & 0x3fff;
            if size as usize == len * count + 4 + extra {
                return Some(kbps);
            }
        }
    }
    None
}

#[derive(Default)]
struct Boxes(Vec<u8>);
impl Boxes {
    fn u32(&mut self, n: u32) {
        self.0.extend_from_slice(&n.to_be_bytes())
    }
    fn u16(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_be_bytes())
    }
    fn pad(&mut self, n: usize) {
        self.0.resize(self.0.len() + n, 0)
    }
    fn atom(&mut self, id: &[u8; 4], body: impl FnOnce(&mut Self)) {
        let start = self.0.len();
        self.u32(0);
        self.0.extend_from_slice(id);
        body(self);
        let len = (self.0.len() - start) as u32;
        self.0[start..start + 4].copy_from_slice(&len.to_be_bytes());
    }
    fn matrix(&mut self) {
        for n in [65536, 0, 0, 0, 65536, 0, 0, 0, 1 << 30] {
            self.u32(n)
        }
    }
}

fn init(width: u16, height: u16, config: &[u8], video_hevc: Option<bool>) -> Vec<u8> {
    let mut out = Boxes::default();
    let audio = video_hevc.is_none();
    let track = if audio { 2 } else { 1 };
    out.atom(b"ftyp", |w| {
        w.0.extend_from_slice(b"iso6\0\0\0\x01isomiso6mp41")
    });
    out.atom(b"moov", |w| {
        w.atom(b"mvhd", |w| {
            w.pad(12);
            w.u32(1000);
            w.u32(0);
            w.u32(65536);
            w.u16(256);
            w.pad(10);
            w.matrix();
            w.pad(24);
            w.u32(3);
        });
        w.atom(b"trak", |w| {
            w.atom(b"tkhd", |w| {
                w.u32(7);
                w.pad(8);
                w.u32(track);
                w.pad(20);
                w.u16(if audio { 256 } else { 0 });
                w.pad(2);
                w.matrix();
                w.u32((width as u32) << 16);
                w.u32((height as u32) << 16);
            });
            w.atom(b"mdia", |w| {
                w.atom(b"mdhd", |w| {
                    w.pad(12);
                    w.u32(1000);
                    w.u32(0);
                    w.u16(0x15c7);
                    w.u16(0)
                });
                w.atom(b"hdlr", |w| {
                    w.pad(8);
                    w.0.extend_from_slice(if audio { b"soun" } else { b"vide" });
                    w.pad(13)
                });
                w.atom(b"minf", |w| {
                    if audio {
                        w.atom(b"smhd", |w| w.pad(8))
                    } else {
                        w.atom(b"vmhd", |w| {
                            w.u32(1);
                            w.pad(8)
                        })
                    }
                    w.atom(b"dinf", |w| {
                        w.atom(b"dref", |w| {
                            w.u32(0);
                            w.u32(1);
                            w.atom(b"url ", |w| w.u32(1))
                        })
                    });
                    w.atom(b"stbl", |w| {
                        w.atom(b"stsd", |w| {
                            w.u32(0);
                            w.u32(1);
                            if audio {
                                w.atom(b"ac-3", |w| {
                                    w.pad(6);
                                    w.u16(1);
                                    w.pad(8);
                                    w.u16(6);
                                    w.u16(16);
                                    w.pad(4);
                                    w.u32(48000 << 16);
                                    w.atom(b"dac3", |w| w.0.extend_from_slice(config));
                                });
                            } else {
                                let hevc = video_hevc == Some(true);
                                w.atom(if hevc { b"hvc1" } else { b"avc1" }, |w| {
                                    w.pad(6);
                                    w.u16(1);
                                    w.pad(16);
                                    w.u16(width);
                                    w.u16(height);
                                    w.u32(0x480000);
                                    w.u32(0x480000);
                                    w.u32(0);
                                    w.u16(1);
                                    w.pad(32);
                                    w.u16(24);
                                    w.u16(65535);
                                    w.atom(if hevc { b"hvcC" } else { b"avcC" }, |w| {
                                        w.0.extend_from_slice(config)
                                    });
                                })
                            }
                        });
                        for atom in [b"stts", b"stsc", b"stsz", b"stco"] {
                            w.atom(atom, |w| w.pad(if atom == b"stsz" { 12 } else { 8 }));
                        }
                    })
                })
            })
        });
        w.atom(b"mvex", |w| {
            w.atom(b"trex", |w| {
                w.u32(0);
                w.u32(track);
                w.u32(1);
                w.pad(12)
            })
        });
    });
    out.0
}

struct Sample {
    time: u32,
    duration: u32,
    size: u32,
    sync: bool,
    offset: i32,
}

#[derive(Default)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct Fragmenter {
    track: u8,
    frame_ns: u32,
    delay: i32,
    cluster: Option<i64>,
    pending: Vec<u8>,
    data: Vec<u8>,
    frames: Vec<Sample>,
    sequence: u32,
    descriptor: Option<[u8; 3]>,
    base: Option<i64>,
    count: i64,
}

impl Fragmenter {
    fn push(&mut self, pts: i64, sync: bool, packet: &[u8]) -> Option<()> {
        if packet.is_empty()
            || self.data.len() + packet.len() > 5 * 1024 * 1024
            || self.frames.len() > 1024
        {
            return None;
        }
        let audio = self.frame_ns == 0;
        let ns = if audio {
            32000000
        } else {
            self.frame_ns as i64
        };
        if self.base.is_none() {
            if !sync && !audio {
                return None;
            }
            self.base = Some(pts);
        }
        let clock = |i: i64| self.base.unwrap() + (i * ns + 500000) / 1000000;
        let dts = clock(self.count);
        let offset = i32::try_from(pts - dts).ok()?;
        if offset.unsigned_abs() > if audio { 2 } else { 450 } {
            return None;
        }
        let duration = (clock(self.count + 1) - dts) as u32;
        self.count += 1;
        self.frames.push(Sample {
            time: u32::try_from(dts).ok()?,
            duration,
            size: packet.len() as u32,
            sync,
            offset,
        });
        self.data.extend_from_slice(packet);
        Some(())
    }

    fn block(&mut self, mut b: &[u8], independent: Option<bool>) -> Option<()> {
        if vint(&mut b, false)? != self.track as u64 {
            return Some(());
        }
        let &[hi, lo, flags, ..] = b else { return None };
        let pts = self.cluster? + i16::from_be_bytes([hi, lo]) as i64 + self.delay as i64;
        b = &b[3..];
        if self.frame_ns > 0 {
            if flags & 6 != 0 {
                return None;
            }
            return self.push(pts, independent.unwrap_or(flags & 128 != 0), b);
        }
        let count = match flags & 6 {
            0 => 1,
            4 => {
                let (&n, rest) = b.split_first()?;
                b = rest;
                n as usize + 1
            }
            _ => return None,
        };
        for i in 0..count {
            let (len, _, desc) = ac3(b)?;
            if self.descriptor.replace(desc).is_some_and(|d| d != desc) {
                return None;
            }
            let (packet, rest) = b.split_at_checked(len)?;
            if pts + (i as i64) * 32 >= 0 {
                self.push(pts + (i as i64) * 32, true, packet)?;
            }
            b = rest;
        }
        b.is_empty().then_some(())
    }

    fn parse(&mut self, mut bytes: &[u8]) -> Option<usize> {
        while !bytes.is_empty() {
            let mut cursor = bytes;
            let Some(tag) = vint(&mut cursor, true) else {
                break;
            };
            let Some(len) = vint(&mut cursor, false) else {
                break;
            };
            if tag == super::CLUSTER {
                self.cluster = None;
                bytes = cursor;
                continue;
            }
            if len > 4 * 1024 * 1024 {
                return None;
            }
            let Some((data, next)) = cursor.split_at_checked(len as usize) else {
                break;
            };
            match tag {
                0xe7 => self.cluster = Some(u32::try_from(uint(data)?).ok()? as i64),
                0xa3 => self.block(data, None)?,
                0xa0 => self.block(field(data, 0xa1)?, Some(field(data, 0xfb).is_none()))?,
                _ => {}
            }
            bytes = next;
        }
        Some(bytes.len())
    }

    fn emit(&mut self) -> Vec<u8> {
        let mut out = Boxes::default();
        if self.sequence == 0
            && let Some(data) = self.descriptor
        {
            out.0 = init(0, 0, &data, None)
        }
        self.sequence += 1;
        let begin = out.0.len();
        let mut offset = 0;
        out.atom(b"moof", |w| {
            w.atom(b"mfhd", |w| {
                w.u32(0);
                w.u32(self.sequence)
            });
            w.atom(b"traf", |w| {
                w.atom(b"tfhd", |w| {
                    w.u32(0x020000);
                    w.u32(if self.frame_ns == 0 { 2 } else { 1 })
                });
                w.atom(b"tfdt", |w| {
                    w.u32(0);
                    w.u32(self.frames[0].time)
                });
                w.atom(b"trun", |w| {
                    w.u32(0x01000f01);
                    w.u32(self.frames.len() as u32);
                    offset = w.0.len();
                    w.u32(0);
                    for sample in self.frames.drain(..) {
                        w.u32(sample.duration);
                        w.u32(sample.size);
                        w.u32(if sample.sync { 0x02000000 } else { 0x01010000 });
                        w.u32(sample.offset as u32);
                    }
                });
            });
        });
        let length = (out.0.len() - begin + 8) as u32;
        out.0[offset..offset + 4].copy_from_slice(&length.to_be_bytes());
        out.atom(b"mdat", |w| w.0.extend_from_slice(&self.data));
        self.data.clear();
        out.0
    }

    fn ingest(&mut self, part: &[u8], flush: bool) -> Option<Vec<u8>> {
        if self.pending.len() + part.len() > 5 * 1024 * 1024 {
            return None;
        }
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(part);
        let left = self.parse(&bytes)?;
        if flush && left > 0 {
            return None;
        }
        let start = bytes.len() - left;
        bytes.copy_within(start.., 0);
        bytes.truncate(left);
        self.pending = bytes;
        if !self.frames.is_empty()
            && (flush || self.frames.len() >= 20 || self.data.len() >= 600000)
        {
            return Some(self.emit());
        }
        Some(Vec::new())
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl Fragmenter {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(track: u8, frame_ns: u32, delay: i32) -> Self {
        Self {
            track,
            frame_ns,
            delay,
            ..Default::default()
        }
    }

    pub fn video_init(&self, width: u16, height: u16, config: &[u8], hevc: bool) -> Vec<u8> {
        if config.len() < 7 {
            return Vec::new();
        }
        init(width, height, config, Some(hevc))
    }

    pub fn append(&mut self, bytes: &[u8], flush: bool) -> Option<Vec<u8>> {
        self.ingest(bytes, flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet() -> Vec<u8> {
        let mut ac = vec![11, 119, 0, 0, 30, 64, 225];
        ac.resize(1792, 0);
        let mut b = vec![
            31, 67, 182, 117, 0xff, 231, 129, 0, 163, 0x4e, 0x05, 131, 0, 0, 132, 1,
        ];
        b.extend_from_slice(&ac);
        b.extend(ac);
        b
    }

    #[test]
    fn splits_laced_dolby_across_reads_and_keeps_timestamp() {
        let bytes = packet();
        assert_eq!(detect_rate(&bytes, 3), Some(448));
        let mut f = Fragmenter::new(3, 0, 43);
        assert!(f.append(&bytes[..1000], false).unwrap().is_empty());
        let result = f.append(&bytes[1000..], true).unwrap();
        assert!(result.windows(4).any(|s| s == b"dac3"));
        let tfdt = result.windows(4).position(|s| s == b"tfdt").unwrap();
        assert_eq!(&result[tfdt + 8..tfdt + 12], &43u32.to_be_bytes());
        assert_eq!(f.count, 2);
        assert!(f.append(&bytes, true).is_none());
    }
    #[test]
    fn video_init_and_rejection_of_partial_blocks() {
        let mut f = Fragmenter::new(1, 20854166, 0);
        assert!(
            f.video_init(3840, 1600, &[1; 24], true)
                .windows(4)
                .any(|s| s == b"hvcC")
        );
        assert!(f.append(&packet()[..99], true).is_none());
    }
}
