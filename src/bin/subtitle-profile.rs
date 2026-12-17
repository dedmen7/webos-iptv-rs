#[cfg(not(target_arch = "wasm32"))]
#[path = "subtitle-profile/consensus.rs"]
mod consensus;
#[cfg(not(target_arch = "wasm32"))]
use std::{env, error::Error, fs};
#[cfg(not(target_arch = "wasm32"))]
use webos_iptv_rs::{
    subtitles::SubtitleProfile,
    sync::{Timing, TimingSection},
};

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let profile = match args.as_slice() {
        [identity, anchors] => speech_profile(identity.as_ref(), anchors.as_ref())?,
        [flag, identity, reference, original] if flag == "--tools" => {
            consensus::profile(identity.as_ref(), reference.as_ref(), original.as_ref())?
        }
        _ => {
            return Err(concat!(
                "Usage: subtitle-profile IDENTITY ANCHORS | ",
                "--tools IDENTITY REFERENCE.srt ORIGINAL.srt"
            )
            .into());
        }
    };
    if !profile.valid() {
        return Err("The measurements do not establish a valid subtitle profile".into());
    }
    println!("{}", serde_json::to_string(&[profile])?);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn speech_profile(
    identity: &std::path::Path,
    anchors: &std::path::Path,
) -> Result<SubtitleProfile, Box<dyn Error>> {
    let mut profile: SubtitleProfile = serde_json::from_str(&fs::read_to_string(identity)?)?;
    let windows = fs::read_to_string(anchors)?;
    let mut windows: Vec<SpeechWindow> = windows
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    windows.sort_by(|left, right| left.start.total_cmp(&right.start));
    profile.sections = find_sections(windows, profile.duration);
    Ok(profile)
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(serde::Deserialize)]
struct SpeechWindow {
    start: f64,
    points: Vec<(f64, f64, u8)>,
}

#[cfg(not(target_arch = "wasm32"))]
struct MeasuredSection {
    first_video: f64,
    last_video: f64,
    offsets: Vec<f64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl MeasuredSection {
    fn offset(&self) -> f64 {
        let mut offsets = self.offsets.clone();
        offsets.sort_by(f64::total_cmp);
        offsets[offsets.len() / 2]
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn find_sections(windows: Vec<SpeechWindow>, duration: f64) -> Vec<TimingSection> {
    let mut measured: Vec<MeasuredSection> = Vec::new();
    let mut extra_anchors = Vec::new();
    for window in windows {
        if let [(subtitle, video, words)] = window.points.as_slice()
            && *words >= 3
            && (window.start..=duration).contains(video)
        {
            extra_anchors.push((*video, video - subtitle));
        }
        let Some(window) = speech_consensus(window, duration) else {
            continue;
        };
        if let Some(last) = measured.last_mut()
            && (last.offset() - window.offset()).abs() <= 1.25
        {
            last.last_video = last.last_video.max(window.last_video);
            last.offsets.extend(window.offsets);
        } else {
            measured.push(window);
        }
    }
    measured.retain(|section| section.offsets.len() >= 3);
    for (video, offset) in extra_anchors {
        for index in 0..measured.len() {
            let after_previous = index == 0 || measured[index - 1].last_video < video;
            let before_next = measured
                .get(index + 1)
                .is_none_or(|next| video < next.first_video);
            let section = &mut measured[index];
            if after_previous && before_next && (offset - section.offset()).abs() <= 0.8 {
                section.first_video = section.first_video.min(video);
                section.last_video = section.last_video.max(video);
                break;
            }
        }
    }
    let mut sections = Vec::new();
    for (index, section) in measured.iter().enumerate() {
        let clock = Timing {
            offset: section.offset(),
            rate: 1.,
        };
        let start_video = if index == 0 {
            0.
        } else {
            measured[index - 1].last_video.midpoint(section.first_video)
        };
        let end_video = measured.get(index + 1).map_or(duration, |next| {
            section.last_video.midpoint(next.first_video)
        });
        let last_source = sections
            .last()
            .map_or(0., |previous: &TimingSection| previous.until);
        let from = clock.subtitle_time(start_video).max(last_source);
        let until = clock.subtitle_time(end_video);
        if from < until {
            sections.push(TimingSection { from, until, clock });
        }
    }
    sections
}

#[cfg(not(target_arch = "wasm32"))]
fn speech_consensus(window: SpeechWindow, duration: f64) -> Option<MeasuredSection> {
    let mut evidence: Vec<_> = window
        .points
        .into_iter()
        .filter(|&(subtitle, video, words)| {
            words >= 3
                && subtitle.is_finite()
                && video.is_finite()
                && subtitle >= 0.
                && (window.start..=duration).contains(&video)
                && (video - subtitle).abs() <= 120.
        })
        .map(|(subtitle, video, _)| (video - subtitle, video))
        .collect();
    evidence.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut groups = evidence.iter().enumerate().map(|(index, anchor)| {
        let end = evidence.partition_point(|candidate| candidate.0 <= anchor.0 + 0.9);
        &evidence[index..end]
    });
    let best = groups.clone().max_by_key(|group| group.len())?;
    if best.len() < 2
        || groups.any(|group| group.len() == best.len() && (group[0].0 - best[0].0).abs() > 1.25)
    {
        return None;
    }
    let anchor_times = || best.iter().map(|(_, time)| *time);
    Some(MeasuredSection {
        first_video: anchor_times().fold(f64::INFINITY, f64::min),
        last_video: anchor_times().fold(0., f64::max),
        offsets: best.iter().map(|(offset, _)| *offset).collect(),
    })
}
