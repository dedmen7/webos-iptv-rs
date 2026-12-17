use super::{Error, SubtitleProfile, Timing, TimingSection, fs};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::{Command, Stdio};
use webos_iptv_rs::{
    subtitles::{decode_bytes, sync_cues},
    sync::Cue,
};

const MIN_LINES: usize = 80;

fn invoke(command: &mut Command, output: &Path) -> Result<Vec<Cue>, Box<dyn Error>> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("Could not start {name}: {error}"))?;
    if !status.success() {
        return Err(format!("{name} could not align the subtitles").into());
    }
    Ok(sync_cues(&decode_bytes(&fs::read(output)?)))
}

fn timestamp(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

// Both programs only need cue times. Keep all dialogue and the playback identity out of subprocesses.
fn timecodes(path: &Path, lines: &[Cue]) -> Result<(), Box<dyn Error>> {
    use std::io::Write;
    let mut file = std::io::BufWriter::new(fs::File::create_new(path)?);
    for (i, cue) in lines.iter().enumerate() {
        writeln!(
            file,
            "{}\n{} --> {}\nLine {}\n",
            i + 1,
            timestamp(cue.start),
            timestamp(cue.end),
            i + 1
        )?;
    }
    file.flush()?;
    Ok(())
}

pub(super) fn profile(
    identity: &Path,
    reference: &Path,
    original: &Path,
) -> Result<SubtitleProfile, Box<dyn Error>> {
    let mut profile: SubtitleProfile = serde_json::from_str(&fs::read_to_string(identity)?)?;
    let text = decode_bytes(&fs::read(original)?);
    let digest = STANDARD_NO_PAD.encode(Sha256::digest(text.as_bytes()));
    if digest != profile.subtitle {
        return Err("Subtitle fingerprint does not match the identity".into());
    }
    let source = sync_cues(&text);
    let trusted = sync_cues(&decode_bytes(&fs::read(reference)?));
    if [&source, &trusted].into_iter().any(|c| {
        !(MIN_LINES..=6000).contains(&c.len())
            || c.windows(2).any(|p| p[1].start <= p[0].start)
            || c[c.len() - 1].start - c[0].start < 900.
    }) {
        return Err("Both tracks need ordered dialogue spanning at least 15 minutes".into());
    }
    let dir = tempfile::tempdir()?;
    let master = dir.path().join("reference.srt");
    let input = dir.path().join("source.srt");
    let global = dir.path().join("global.srt");
    let edited = dir.path().join("edited.srt");
    timecodes(&master, &trusted)?;
    timecodes(&input, &source)?;
    let global = invoke(
        Command::new("ffsubsync")
            .arg(&master)
            .arg("-i")
            .arg(&input)
            .arg("-o")
            .arg(&global),
        &global,
    )?;
    let edited = invoke(
        Command::new("alass-cli").args([&master, &input, &edited]),
        &edited,
    )?;
    profile.sections = combine(&source, &trusted, &global, &edited)
        .ok_or("The tools and reference do not agree on a reliable alignment")?;
    Ok(profile)
}

fn near(reference: &[Cue], time: f64) -> bool {
    let index = reference.partition_point(|c| c.start < time - 0.3);
    reference.get(index).is_some_and(|c| c.start <= time + 0.3)
}

// FFsubsync establishes the global scale. ALASS supplies possible cuts and offsets on that clock.
fn combine(
    source: &[Cue],
    reference: &[Cue],
    global: &[Cue],
    edited: &[Cue],
) -> Option<Vec<TimingSection>> {
    if source.len() != global.len() || source.len() != edited.len() || source.len() < MIN_LINES {
        return None;
    }
    let span = |track: &[Cue]| track[track.len() - 1].start - track[0].start;
    let rate = span(global) / span(source);
    let base = Timing {
        rate,
        offset: global[0].start - rate * source[0].start,
    };
    if base != base.bounded()
        || source
            .iter()
            .zip(global)
            .any(|(s, g)| (base.video_time(s.start) - g.start).abs() > 0.03)
    {
        return None;
    }
    let offsets: Vec<_> = source
        .iter()
        .zip(edited)
        .map(|(s, e)| e.start - rate * s.start)
        .collect();
    let mut first = 0;
    let mut sections = Vec::new();
    let mut shared = false;
    for end in 1..=source.len() {
        if end < source.len() && (offsets[end] - offsets[end - 1]).abs() < 0.5 {
            continue;
        }
        let lines = &source[first..end];
        if lines.len() < 24 || sections.len() >= 128 {
            return None;
        }
        let mut sample = offsets[first..end].to_vec();
        let offset = *sample
            .select_nth_unstable_by(lines.len() / 2, f64::total_cmp)
            .1;
        if sample.iter().any(|delta| (delta - offset).abs() > 0.12) {
            return None;
        }
        shared |= (base.offset - offset).abs() < 0.25;
        let clock = Timing { rate, offset };
        let support: Vec<_> = lines
            .iter()
            .map(|line| near(reference, clock.video_time(line.start)))
            .collect();
        if support.iter().filter(|ok| **ok).count() * 5 < lines.len() * 3
            || support
                .windows(24)
                .any(|w| w.iter().filter(|ok| **ok).count() < 8)
            || (first > 0 && !support[0])
            || (end < source.len() && !*support.last()?)
        {
            return None;
        }
        sections.push(TimingSection {
            from: lines[0].start,
            until: lines.iter().map(|c| c.end).max_by(f64::total_cmp)?,
            clock,
        });
        first = end;
    }
    shared.then_some(sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(rate: f64, offset: f64, cut: f64) -> Vec<Cue> {
        (0..400)
            .map(|i| {
                let t = 20. + i as f64 * 5.13 + ((i * 73) % 29) as f64 / 19.;
                let start = t * rate + offset + if i >= 175 { cut } else { 0. };
                Cue {
                    start,
                    end: start + 1.,
                }
            })
            .collect()
    }
    #[test]
    fn combines_speed_with_independently_verified_edits() {
        let source = lines(1., 0., 0.);
        let global = lines(1.001, 1.3, 0.);
        let reference = lines(1.001, 1.3, 7.);
        let sections = combine(&source, &reference, &global, &reference).unwrap();
        assert_eq!(sections.len(), 2);
        for (cue, correct) in source.iter().zip(&reference) {
            let clock = sections.iter().find(|s| s.covers(cue.start)).unwrap().clock;
            assert!((clock.video_time(cue.start) - correct.start).abs() < 0.001);
        }
        assert!(combine(&source, &reference, &source, &reference).is_none());
        assert!(combine(&source, &reference, &global, &global).is_none());
        assert!(combine(&source, &reference, &global, &reference[1..]).is_none());
    }
}
