use crate::sync::{Cue, Timing, TimingSection};

const MIN_LINES: usize = 80;
const MIN_SCORE: f64 = 0.52;
const STAMP_TOLERANCE: f64 = 0.18;
const MAX_LINES: usize = 6000;
const RATES: [f64; 7] = [
    1.,
    1000. / 1001.,
    1001. / 1000.,
    24. / 25.,
    25. / 24.,
    24_000. / 25_025.,
    25_025. / 24_000.,
];

struct Fit {
    clock: Timing,
    score: f64,
}

// Each bin counts candidate subtitle-to-video offsets in 100 ms units.
fn peak(source: &[f64], reference: &[u32], rate: f64) -> Option<f64> {
    let mut bins = [0u32; 245];
    let mut first = 0;
    let sample = source.len() / 6;
    for (i, &time) in source.iter().enumerate() {
        let expected = time * rate * 1000.;
        while first < reference.len() && f64::from(reference[first]) < expected - 12_400. {
            first += 1;
        }
        for &stamp in &reference[first..] {
            let delta = f64::from(stamp) - expected;
            if delta > 12_400. {
                break;
            }
            if delta.abs() > 12_000. {
                // Clipped pairs can support only the nearest edge of the offset range.
                bins[if delta < 0. { 1 } else { 243 }] += 1;
                continue;
            }
            let bucket = (delta / 100. + 0.5_f64.copysign(delta)) as i32;
            bins[(bucket + 122) as usize] += 1;
        }
        // Every sixth needs 40% support. Include clipped edge pairs in the upper bound.
        if sample >= MIN_LINES
            && i + 1 == sample
            && !bins
                .windows(9)
                .any(|w| w.iter().sum::<u32>() * 5 >= sample as u32 * 2)
        {
            return None;
        }
    }
    bins[1] = 0;
    bins[243] = 0;
    let peaks = bins.windows(5).map(|w| w.iter().sum::<u32>()).enumerate();
    let (bin, count) = peaks.clone().max_by_key(|&(_, count)| count)?;
    // Away from the clipped ends, nine bins bound every possible pair within 350 ms.
    if (4..=236).contains(&bin) {
        let potential = bins[bin - 2..=bin + 6].iter().sum::<u32>() as usize;
        if potential as f64 / (source.len().max(reference.len()) as f64) < MIN_SCORE {
            return None;
        }
    }
    if peaks
        .into_iter()
        .any(|(i, other)| i.abs_diff(bin) >= 6 && other * 10 >= count * 9)
    {
        return None;
    }
    Some((bin as f64 - 120.) / 10.)
}

fn median(values: &mut [f64]) -> f64 {
    *values
        .select_nth_unstable_by(values.len() / 2, f64::total_cmp)
        .1
}

fn fit(source: &[f64], reference: &[u32], rate: f64) -> Option<Fit> {
    let center = peak(source, reference, rate)?;
    let mut pairs = Vec::with_capacity(source.len().min(reference.len()));
    let mut index = 0;
    for (number, &line) in source.iter().enumerate() {
        let expected = line * rate + center;
        while index < reference.len() && f64::from(reference[index]) * 0.001 < expected - 0.35 {
            index += 1;
        }
        if let Some(&time) = reference.get(index) {
            let offset = f64::from(time) * 0.001 - line * rate;
            if (offset - center).abs() <= 0.35 {
                pairs.push((number, offset));
                index += 1;
            }
        }
    }
    let score = pairs.len() as f64 / source.len().max(reference.len()) as f64;
    if score < MIN_SCORE || pairs.len() < MIN_LINES * 3 / 4 {
        return None;
    }
    let offset = median(&mut pairs.iter().map(|p| p.1).collect::<Vec<_>>());
    // Each bit records one line, with the most recent line in the low bit.
    let width = (source.len() / 10).clamp(8, 24);
    let window = (1_u32 << width) - 1;
    let mut support = 0_u32;
    let mut next = 0;
    for i in 0..source.len() {
        support <<= 1;
        if let Some(&(number, delta)) = pairs.get(next)
            && i == number
        {
            support |= u32::from((delta - offset).abs() <= 0.25);
            next += 1;
        }
        if (i >= 6 && (support & 0x7f).count_ones() < 2)
            || (i + 1 >= width && (support & window).count_ones() * 4 < width as u32)
        {
            return None;
        }
    }
    // A strict majority within tolerance is equivalent to checking the upper median.
    let mut start = 0;
    let mut remaining = pairs.as_slice();
    for segment in 1..=6 {
        let end = source.len() * segment / 6;
        let count = remaining.partition_point(|&(i, _)| i < end);
        let (part, rest) = remaining.split_at(count);
        let close = part.iter().filter(|p| (p.1 - offset).abs() <= 0.16).count();
        if count * 5 < (end - start) * 2 || close * 2 <= count {
            return None;
        }
        remaining = rest;
        start = end;
    }
    Some(Fit {
        clock: Timing { rate, offset },
        score,
    })
}

pub(crate) enum Alignment {
    Insufficient,
    Unmatched,
    Verified(Vec<TimingSection>),
}

struct Candidate {
    sections: Vec<TimingSection>,
    score: f64,
}

impl Candidate {
    fn conflicts(&self, other: &Self) -> bool {
        self.sections.len() != other.sections.len()
            || self.sections.iter().zip(&other.sections).any(|(a, b)| {
                a.clock.rate != b.clock.rate
                    || (a.clock.offset - b.clock.offset).abs() > 0.4
                    || a.from != b.from
            })
    }
}

fn section(cues: &[Cue], clock: Timing) -> Option<TimingSection> {
    let from = cues.first()?.start;
    let until = cues.iter().map(|cue| cue.end).max_by(f64::total_cmp)?;
    Some(TimingSection { from, until, clock })
}

fn error_ms(time: f64, reference: &[u32]) -> f64 {
    let ms = time * 1000.;
    let i = reference.partition_point(|&stamp| f64::from(stamp) < ms);
    reference[i.saturating_sub(1)..(i + 1).min(reference.len())]
        .iter()
        .map(|&stamp| (f64::from(stamp) - ms).abs())
        .fold(360., f64::min)
}

// Count supported lines, so a few milliseconds of jitter cannot break a tie at a missing line.
fn boundary(times: &[f64], reference: &[u32], left: Timing, right: Timing) -> Option<usize> {
    let matches = |clock: Timing| {
        let low = clock.video_time(times[0]) * 1000. - 250.;
        let mut next = reference.partition_point(|&stamp| f64::from(stamp) < low);
        times.iter().map(move |&time| {
            let expected = clock.video_time(time) * 1000.;
            while next < reference.len() && f64::from(reference[next]) < expected - 250. {
                next += 1;
            }
            i32::from(next < reference.len() && f64::from(reference[next]) <= expected + 250.)
        })
    };
    let mut support = 0;
    let mut best = 0;
    let mut cut = None;
    for (i, (before, after)) in matches(left).zip(matches(right)).enumerate() {
        support += before - after;
        if support > best {
            best = support;
            cut = Some(i + 1);
        } else if support == best {
            cut = None;
        }
    }
    cut
}

const MIN_SECTION: usize = 160;

fn distinct_sections(left: TimingSection, right: TimingSection) -> bool {
    left.until <= right.from
        && left.video_range().end <= right.video_range().start
        && (left.clock.offset - right.clock.offset).abs() >= 0.8
}

// With complete tracks, a nearby timestamp already paired to its own line cannot be reused.
fn paired_edits(cues: &[Cue], source: &[f64], reference: &[u32], rate: f64) -> Option<Candidate> {
    if source.len() != reference.len() {
        return None;
    }
    let offset = |i: usize| f64::from(reference[i]) * 0.001 - source[i] * rate;
    let mut start = 0;
    let mut sections = Vec::new();
    for end in 1..=source.len() {
        if end < source.len() && (offset(end) - offset(end - 1)).abs() < 0.4 {
            continue;
        }
        if end - start < MIN_SECTION || (end == source.len() && start == 0) {
            return None;
        }
        let local = fit(&source[start..end], &reference[start..end], rate)?;
        let part = section(&cues[start..end], local.clock)?;
        if sections
            .last()
            .is_some_and(|&prev| !distinct_sections(prev, part))
            || (start..end).any(|i| (offset(i) - part.clock.offset).abs() > STAMP_TOLERANCE)
        {
            return None;
        }
        sections.push(part);
        start = end;
    }
    Some(Candidate {
        sections,
        score: 1.,
    })
}

fn claim_stamps(
    lines: impl Iterator<Item = f64>,
    mut stamps: impl Iterator<Item = f64>,
) -> (usize, usize) {
    let mut stamp = stamps.next();
    let mut count = 0;
    let mut end = 0;
    for (i, time) in lines.enumerate() {
        let Some(target) = stamp else { break };
        if time > target + 0.3 {
            break;
        }
        if time >= target - 0.3 {
            count += 1;
            end = i + 1;
            stamp = stamps.next();
        }
    }
    (count, end)
}

// Match from both ends without spending an index entry twice. A missing stamp can
// leave several cuts possible, even when both clocks have strong local support.
fn paired_boundary(cues: &[Cue], reference: &[u32], left: Timing, right: Timing) -> Option<usize> {
    let low = left
        .video_time(cues[0].start)
        .max(right.video_time(cues[0].start))
        + 0.3;
    let high = left
        .video_time(cues.last()?.start)
        .min(right.video_time(cues.last()?.start))
        - 0.3;
    let first = reference.partition_point(|&v| f64::from(v) * 0.001 < low);
    let last = reference.partition_point(|&v| f64::from(v) * 0.001 <= high);
    let stamps = reference.get(first..last)?;
    let (before, start) = claim_stamps(
        cues.iter().map(|cue| left.video_time(cue.start)),
        stamps.iter().map(|&ms| f64::from(ms) * 0.001),
    );
    let (after, length) = claim_stamps(
        cues.iter().rev().map(|cue| -right.video_time(cue.start)),
        stamps.iter().rev().map(|&ms| -f64::from(ms) * 0.001),
    );
    const CONTEXT: usize = 5;
    if before.min(after) < CONTEXT || before + after != stamps.len() {
        return None;
    }
    let end = cues.len() - length;
    // Use end times to exclude overlaps only when nearby dialogue is also nonoverlapping.
    let separate = end > start
        && cues[start - CONTEXT..end + CONTEXT]
            .windows(2)
            .all(|pair| pair[0].end <= pair[1].start);
    let mut viable = (start..=end).filter(|&cut| {
        let previous = cues[cut - 1];
        let next = right.video_time(cues[cut].start);
        let gap = next - left.video_time(previous.start);
        // Keep near-coincident starts ambiguous and allow 300 ms of uncertainty on each clock.
        gap >= -0.6
            && (!separate
                || gap.abs() <= 2. * STAMP_TOLERANCE
                || left.video_time(previous.end) <= next + 0.6)
    });
    let cut = viable.next()?;
    viable.next().is_none().then_some(cut)
}

// Require an exclusive, ordered match for every retained stamp across the whole track.
fn covers_index(corrected: &[f64], reference: &[u32]) -> bool {
    let mut i = 0;
    for &stamp in reference {
        let time = f64::from(stamp) * 0.001;
        while i < corrected.len() && corrected[i] < time - STAMP_TOLERANCE {
            i += 1;
        }
        if i == corrected.len()
            || corrected[i] > time + STAMP_TOLERANCE
            || (i > 0 && corrected[i - 1] >= time - STAMP_TOLERANCE)
            || corrected
                .get(i + 1)
                .is_some_and(|&next| next <= time + STAMP_TOLERANCE)
        {
            return false;
        }
        i += 1;
    }
    true
}

fn verified_join(
    left: TimingSection,
    right: TimingSection,
    around: &[f64],
    reference: &[u32],
) -> bool {
    let last = around[MIN_SECTION - 1];
    if !distinct_sections(left, right)
        || right.clock.video_time(right.from) - left.clock.video_time(last) <= 2. * STAMP_TOLERANCE
        || (last - around[MIN_SECTION - 2]) * left.clock.rate <= 2. * STAMP_TOLERANCE
        || (around[MIN_SECTION + 1] - right.from) * right.clock.rate <= 2. * STAMP_TOLERANCE
    {
        return false;
    }
    // Both adjacent lines must specifically support their own clock.
    [
        (last, left.clock, right.clock),
        (right.from, right.clock, left.clock),
    ]
    .into_iter()
    .all(|(time, chosen, other)| {
        error_ms(chosen.video_time(time), reference) <= STAMP_TOLERANCE * 1000.
            && error_ms(other.video_time(time), reference) >= 300.
    })
}

#[derive(Clone, Copy)]
enum Evidence {
    Single,
    Combined,
}

fn split_fit(
    cues: &[Cue],
    source: &[f64],
    reference: &[u32],
    rate: f64,
    evidence: Evidence,
) -> Option<Candidate> {
    const WINDOW: usize = 112;
    const STRIDE: usize = MIN_SECTION - WINDOW;
    if source.len() < 2 * MIN_SECTION {
        return None;
    }
    if let Some(exact) = paired_edits(cues, source, reference, rate) {
        return Some(exact);
    }
    let block = |times: &[f64]| {
        let low = times.first()? * rate * 1000. - 12000.;
        let high = times.last()? * rate * 1000. + 12000.;
        let first = reference.partition_point(|&v| f64::from(v) < low);
        let last = reference.partition_point(|&v| f64::from(v) <= high);
        fit(times, &reference[first..last], rate)
    };
    let head = block(&source[..MIN_SECTION])?.clock;
    let tail = block(&source[source.len() - MIN_SECTION..])?.clock;

    // Every eligible middle section contains at least one full window, including A-B-A edits.
    let interior = &source[MIN_SECTION..source.len() - MIN_SECTION];
    let anchors = interior
        .windows(WINDOW)
        .enumerate()
        .step_by(STRIDE)
        .filter_map(|(i, times)| Some((MIN_SECTION + i + WINDOW / 2, block(times)?.clock)))
        .chain(std::iter::once((source.len() - MIN_SECTION / 2, tail)));
    let mut previous = MIN_SECTION / 2;
    let mut current = head;
    let mut start = 0;
    let mut segments = Vec::new();
    let partial = reference.len() < source.len() && reference.len() * 4 >= source.len() * 3;
    let mut needs_pairing = matches!(evidence, Evidence::Combined);
    for (center, clock) in anchors {
        if (clock.offset - current.offset).abs() >= 0.8 {
            let window = &source[previous..center];
            let end = previous
                + match boundary(window, reference, current, clock) {
                    Some(cut) => cut,
                    None if partial => {
                        needs_pairing = true;
                        paired_boundary(&cues[previous..center], reference, current, clock)?
                    }
                    None => return None,
                };
            if end < start + MIN_SECTION || source.len() - end < MIN_SECTION {
                return None;
            }
            segments.push((start..end, current));
            start = end;
            current = clock;
        }
        previous = center;
    }
    if segments.is_empty() {
        return None;
    }
    segments.push((start..source.len(), current));

    let mut sections = Vec::with_capacity(segments.len());
    let mut score = 1.0_f64;
    let mut corrected = Vec::with_capacity(source.len());
    for (range, expected) in segments {
        let local = block(&source[range.clone()])?;
        let part = section(&cues[range.clone()], local.clock)?;
        if (local.clock.offset - expected.offset).abs() > 0.2 {
            return None;
        }
        if let Some(&left) = sections.last() {
            let around = range.start - MIN_SECTION..range.start + MIN_SECTION;
            if !verified_join(left, part, &source[around.clone()], reference) {
                if !partial
                    || !distinct_sections(left, part)
                    || paired_boundary(&cues[around], reference, left.clock, part.clock)
                        != Some(MIN_SECTION)
                {
                    return None;
                }
                needs_pairing = true;
            }
        }
        score = score.min(local.score);
        corrected.extend(
            source[range]
                .iter()
                .map(|&time| part.clock.video_time(time)),
        );
        sections.push(part);
    }
    // Recheck the entire corrected timeline against the original index, without another speed change.
    if needs_pairing && !covers_index(&corrected, reference) {
        return None;
    }
    let check = fit(&corrected, reference, 1.)?;
    if check.clock.offset.abs() >= 0.25 {
        return None;
    }
    Some(Candidate {
        sections,
        score: score.min(check.score),
    })
}

fn comparable_index(reference: &[u32]) -> bool {
    (MIN_LINES..=MAX_LINES).contains(&reference.len())
        && reference.windows(2).all(|p| p[1] > p[0])
        && reference.windows(64).all(|w| w[63] - w[0] > 24000)
        && reference[reference.len() - 1] - reference[0] >= 900000
}

// Only fill holes from the same timeline. The merged index must still pass every stamp check.
fn complementary_index(tracks: &[Vec<u32>], lines: usize) -> Option<Vec<u32>> {
    if !(2..=4).contains(&tracks.len()) {
        return None;
    }
    let usable: Vec<_> = tracks.iter().filter(|t| comparable_index(t)).collect();
    if usable.len() < 2
        || usable
            .iter()
            .any(|t| t.len() >= lines || t.len() * 4 < lines * 3)
    {
        return None;
    }
    let mut merged = usable[0].clone();
    for track in &usable[1..] {
        let mut next = Vec::with_capacity(lines);
        let mut remaining = track.as_slice();
        for &stamp in &merged {
            while let Some((&other, rest)) = remaining.split_first() {
                if other > stamp {
                    break;
                }
                if other < stamp {
                    next.push(other);
                }
                remaining = rest;
            }
            next.push(stamp);
            if next.len() + remaining.len() > lines {
                return None;
            }
        }
        next.extend_from_slice(remaining);
        merged = next;
    }
    (usable
        .iter()
        .all(|t| t.len() < merged.len() && t.len() * 5 >= merged.len() * 4)
        && comparable_index(&merged))
    .then_some(merged)
}

// A combined clock must match every stamp. Reject impossible spans before scanning the track.
fn possible_span(source: &[f64], reference: &[u32], rate: f64) -> bool {
    let first = f64::from(reference[0]) * 0.001;
    // The peak is within 12 seconds. Allow 350 ms for fitting and 180 ms for the stamp.
    let limit = 12. + 0.35 + STAMP_TOLERANCE + 0.001;
    let tolerance = 2. * STAMP_TOLERANCE + 0.001;
    let start = source.partition_point(|&time| time * rate < first - limit);
    let checkpoints = [
        reference.len() - 1,
        reference.len() / 2,
        reference.len() / 4,
    ];
    for (attempt, &line) in source[start..].iter().enumerate() {
        let offset = first - line * rate;
        if offset < -limit {
            break;
        }
        // Fall back to the full fit when many cues crowd the opening.
        if attempt == 8
            || checkpoints.iter().all(|&index| {
                let time = f64::from(reference[index]) * 0.001 - offset;
                let i = source.partition_point(|&cue| cue * rate < time - tolerance);
                i < source.len() && source[i] * rate <= time + tolerance
            })
        {
            return true;
        }
    }
    false
}

fn candidates(
    cues: &[Cue],
    source: &[f64],
    reference: &[u32],
    evidence: Evidence,
) -> impl Iterator<Item = Candidate> {
    RATES.into_iter().filter_map(move |rate| {
        if (matches!(evidence, Evidence::Single) || possible_span(source, reference, rate))
            && let Some(full) = fit(source, reference, rate)
        {
            if matches!(evidence, Evidence::Combined) {
                let corrected: Vec<_> = source
                    .iter()
                    .map(|&time| full.clock.video_time(time))
                    .collect();
                if !covers_index(&corrected, reference) {
                    return None;
                }
            }
            // Ignore small deviations only after verifying the measured clock.
            let clock = if full.clock.rate == 1. && full.clock.offset.abs() < 0.25 {
                Timing::default()
            } else {
                full.clock
            };
            return Some(Candidate {
                sections: vec![section(cues, clock)?],
                score: full.score,
            });
        }
        split_fit(cues, source, reference, rate, evidence)
    })
}

pub(crate) fn analyze(cues: &[Cue], tracks: &[Vec<u32>]) -> Alignment {
    if !(MIN_LINES..=MAX_LINES).contains(&cues.len())
        || cues
            .iter()
            .any(|c| !c.start.is_finite() || c.start < 0. || !c.end.is_finite() || c.end <= c.start)
        || cues.windows(2).any(|p| p[1].start <= p[0].start)
        || cues[cues.len() - 1].start - cues[0].start < 900.
    {
        return Alignment::Insufficient;
    }
    let source: Vec<_> = cues.iter().map(|c| c.start).collect();
    let mut fits = Vec::new();
    let mut comparable = false;
    for (i, reference) in tracks.iter().enumerate() {
        if !comparable_index(reference) || tracks[..i].contains(reference) {
            continue;
        }
        comparable = true;
        fits.extend(candidates(cues, &source, reference, Evidence::Single));
    }
    if !comparable {
        return Alignment::Insufficient;
    }
    if fits.is_empty()
        && let Some(merged) = complementary_index(tracks, source.len())
    {
        fits.extend(candidates(cues, &source, &merged, Evidence::Combined));
    }
    fits.sort_by(|a, b| a.score.total_cmp(&b.score));
    let Some(best) = fits.pop() else {
        return Alignment::Unmatched;
    };
    if fits
        .iter()
        .any(|other| best.score - other.score < 0.10 && best.conflicts(other))
    {
        return Alignment::Insufficient;
    }
    Alignment::Verified(best.sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn estimate(cues: &[Cue], tracks: &[Vec<u32>]) -> Option<Timing> {
        match analyze(cues, tracks) {
            Alignment::Verified(sections) if sections.len() == 1 => Some(sections[0].clock),
            _ => None,
        }
    }

    #[test]
    fn splits_only_at_a_verified_break_between_dialogue_lines() {
        let times: Vec<_> = (0..600)
            .map(|i| 20000 + i * 10200 + (i * 102031) % 6919)
            .collect();
        for rate in [1., 1000. / 1001.] {
            for jump in [-2., 7.] {
                let mut lines = external(&times, Timing { rate, offset: 0. });
                for cue in &mut lines[323..] {
                    cue.start += jump;
                    cue.end += jump;
                }
                let Alignment::Verified(sections) = analyze(&lines, std::slice::from_ref(&times))
                else {
                    panic!("missing edit at rate {rate} jump {jump}")
                };
                assert_eq!(sections.len(), 2);
                for (cue, stamp) in lines.iter().zip(&times) {
                    let section = sections.iter().find(|part| part.covers(cue.start)).unwrap();
                    assert!(
                        (section.clock.video_time(cue.start) - f64::from(*stamp) / 1000.).abs()
                            < 0.17
                    );
                }
                let mut incomplete = times.clone();
                incomplete.remove(323);
                assert!(!matches!(
                    analyze(&lines, &[incomplete]),
                    Alignment::Verified(_)
                ));
            }
        }
    }

    fn edited_dialogue(offsets: &[f64], rate: f64) -> (Vec<u32>, Vec<Cue>, Vec<usize>) {
        let mut times = Vec::new();
        let mut source = Vec::new();
        let mut cuts = Vec::new();
        let mut stamp = 20_000;
        for (part, &offset) in offsets.iter().enumerate() {
            stamp += 16_000;
            if part > 0 {
                cuts.push(times.len());
            }
            let start = times.len();
            let length = 160 + part * 13;
            for line in 0..length {
                let i = times.len() as u32;
                // Keep both boundary lines distinct from neighboring dialogue on either clock.
                stamp += if line == 1 || line == length - 1 {
                    12_500
                } else {
                    2600 + ((i * 193) ^ (i * i * 31)) % 4813
                };
                times.push(stamp);
            }
            source.extend(external(&times[start..], Timing { offset, rate }));
        }
        (times, source, cuts)
    }

    #[test]
    fn verifies_multiple_edits_even_when_the_ending_returns_to_the_opening_clock() {
        for rate in [1., 1000. / 1001., 25. / 24.] {
            for offsets in [
                &[0., -7., 1.4][..],
                &[0., 4.5, 0.],
                &[-1., 3., -4., 6., 0., -1.],
            ] {
                let (times, source, cuts) = edited_dialogue(offsets, rate);
                let reference = times
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i % 7 != 2 || cuts.iter().any(|cut| cut.abs_diff(*i) <= 1))
                    .map(|(_, t)| *t)
                    .collect();
                let Alignment::Verified(parts) = analyze(&source, &[reference]) else {
                    panic!("missing edits {offsets:?} at {rate}")
                };
                assert_eq!(parts.len(), offsets.len());
                let saved = serde_json::to_string(&parts).unwrap();
                let reopened: Vec<TimingSection> = serde_json::from_str(&saved).unwrap();
                for (line, stamp) in source.iter().zip(times) {
                    let part = reopened.iter().find(|p| p.covers(line.start)).unwrap();
                    assert!(
                        (part.clock.video_time(line.start) - f64::from(stamp) / 1000.).abs() < 0.16
                    );
                }
            }
        }
    }

    #[test]
    fn short_return_to_original_timing_blocks_the_whole_profile() {
        let (reference, mut lines, _) = edited_dialogue(&[0., 4.5, 0.], 1.);
        for line in &mut lines[244..251] {
            line.start += 4.5;
            line.end += 4.5;
        }
        let incomplete = reference
            .iter()
            .enumerate()
            .filter(|(index, _)| index % 8 != 0)
            .map(|(_, time)| *time)
            .collect();
        for stamps in [reference, incomplete] {
            assert!(matches!(analyze(&lines, &[stamps]), Alignment::Unmatched));
        }
    }

    #[test]
    fn keeps_small_offsets_inside_a_verified_sequence_of_edits() {
        let (reference, lines, _) = edited_dialogue(&[1., 0.19, -4.], 1.);
        let Alignment::Verified(parts) = analyze(&lines, &[reference]) else {
            panic!("expected three clocks")
        };
        assert_eq!(parts.len(), 3);
        assert!((parts[1].clock.offset - 0.19).abs() < 0.03);
        let (reference, lines, _) = edited_dialogue(&[0.19, 0.19, 0.19], 1.);
        assert_eq!(estimate(&lines, &[reference]), Some(Timing::default()));
    }

    #[test]
    fn a_complete_one_to_one_match_disambiguates_a_neighbor_at_a_cut() {
        let (mut reference, mut lines, joins) = edited_dialogue(&[0., 4.5, 0.], 1.);
        let after = joins[1];
        reference[after + 1] = reference[after] + 4500;
        lines[after + 1].start = f64::from(reference[after + 1]) * 0.001;
        lines[after + 1].end = lines[after + 1].start + 1.;
        let Alignment::Verified(parts) = analyze(&lines, std::slice::from_ref(&reference)) else {
            panic!("each cue has its own distinct timestamp")
        };
        assert_eq!(parts.len(), 3);
        assert!(parts[2].covers(lines[after].start));
        reference.remove(after);
        assert!(!matches!(
            analyze(&lines, &[reference]),
            Alignment::Verified(_)
        ));
    }

    #[test]
    fn resolves_an_incomplete_index_only_when_the_neighbor_is_already_paired() {
        let (mut reference, mut lines, joins) = edited_dialogue(&[0., 4.5, 0.], 1.);
        let after = joins[1];
        reference[after + 1] = reference[after] + 4500;
        lines[after + 1].start = f64::from(reference[after + 1]) * 0.001;
        lines[after + 1].end = lines[after + 1].start + 1.;
        let partial: Vec<_> = reference
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 8 != 2 || joins.iter().any(|j| i.abs_diff(*j) <= 1))
            .map(|(_, t)| *t)
            .collect();
        let Alignment::Verified(parts) = analyze(&lines, std::slice::from_ref(&partial)) else {
            panic!("neighbor has its own timestamp even with a partial index")
        };
        assert_eq!(parts.len(), 3);
        for (line, stamp) in lines.iter().zip(&reference) {
            let part = parts.iter().find(|p| p.covers(line.start)).unwrap();
            assert!((part.clock.video_time(line.start) - f64::from(*stamp) * 0.001).abs() < 0.18);
        }

        // Without the first stamp, both assignments are plausible.
        let mut missing = partial.clone();
        missing.retain(|&t| t != reference[after]);
        assert!(!matches!(
            analyze(&lines, &[missing]),
            Alignment::Verified(_)
        ));
        let mut stray = partial;
        stray.insert(1, stray[0] + 900);
        assert!(!matches!(analyze(&lines, &[stray]), Alignment::Verified(_)));
    }

    #[test]
    fn only_bridges_a_missing_line_when_the_alternative_reverses_dialogue() {
        for missing_before in [true, false] {
            let (mut reference, mut lines, joins) = edited_dialogue(&[6., -2., 1.], 1.);
            let cut = joins[0];
            let (missing, offset) = if missing_before {
                reference[cut - 1] = reference[cut - 2] + 4500;
                (cut - 1, 6.)
            } else {
                reference[cut] = reference[cut + 1] - 4500;
                (cut, -2.)
            };
            lines[missing].start = f64::from(reference[missing]) * 0.001 - offset;
            lines[missing].end = lines[missing].start + 1.;
            let mut partial = reference.clone();
            partial.remove(missing);
            let Alignment::Verified(parts) = analyze(&lines, &[partial]) else {
                panic!("only one cut preserves dialogue order")
            };
            assert_eq!(parts.len(), 3);
            assert!(parts[0].covers(lines[cut - 1].start));
            assert!(parts[1].covers(lines[cut].start));
        }
    }

    #[test]
    fn checks_the_end_of_a_missing_line_before_placing_an_edit() {
        let (mut reference, mut lines, cuts) = edited_dialogue(&[6., -2., 1.], 1.);
        let cut = cuts[0];
        let next = lines[cut + 1].start;
        lines[cut] = Cue {
            start: next - 8.6,
            end: next - 7.,
        };
        reference.remove(cut);
        let Alignment::Verified(parts) = analyze(&lines, std::slice::from_ref(&reference)) else {
            panic!("the other cut leaves a full second of overlap")
        };
        assert_eq!(parts[1].from, lines[cut].start);

        lines[cut].end = lines[cut].start + 0.4;
        assert!(matches!(
            analyze(&lines, std::slice::from_ref(&reference)),
            Alignment::Unmatched
        ));
        lines[cut].end = next - 7.;
        lines[cut + 2].end = lines[cut + 3].start + 0.5;
        assert!(matches!(
            analyze(&lines, &[reference]),
            Alignment::Unmatched
        ));
    }

    #[test]
    fn only_bridges_two_missing_stamps_if_every_other_cut_would_overlap() {
        let (mut reference, mut lines, cuts) = edited_dialogue(&[6., -2., 1.], 1.);
        let cut = cuts[0];
        let next = lines[cut + 2].start;
        lines[cut] = Cue {
            start: next - 17.2,
            end: next - 15.6,
        };
        lines[cut + 1] = Cue {
            start: next - 8.6,
            end: next - 7.,
        };
        reference.drain(cut..cut + 2);
        let Alignment::Verified(parts) = analyze(&lines, std::slice::from_ref(&reference)) else {
            panic!("only the first cut keeps all cues separate")
        };
        assert_eq!(parts[1].from, lines[cut].start);
        lines[cut + 1].end = next - 8.2;
        assert!(matches!(
            analyze(&lines, &[reference]),
            Alignment::Unmatched
        ));
    }

    #[test]
    fn complementary_indexes_must_agree_at_every_retained_stamp() {
        let (reference, lines, cuts) = edited_dialogue(&[1., -4., 2., -2.], 1.);
        let partial = |skip| {
            reference
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != skip && *i % 12 != 5)
                .map(|(_, time)| *time)
                .collect::<Vec<_>>()
        };
        let first = partial(cuts[0]);
        let second = partial(cuts[1]);
        for track in [&first, &second] {
            assert!(matches!(
                analyze(&lines, std::slice::from_ref(track)),
                Alignment::Unmatched
            ));
        }
        for tracks in [
            [first.clone(), second.clone()],
            [second.clone(), first.clone()],
        ] {
            let Alignment::Verified(parts) = analyze(&lines, &tracks) else {
                panic!("each missing boundary has independent evidence")
            };
            assert_eq!(parts.len(), 4);
            for (right, &cut) in parts.iter().skip(1).zip(&cuts) {
                assert_eq!(right.from, lines[cut].start);
            }
        }
        let mut conflict = second;
        conflict[8] += 800;
        assert!(!matches!(
            analyze(&lines, &[first, conflict]),
            Alignment::Verified(_)
        ));
    }

    #[test]
    fn one_stamp_cannot_verify_both_sides_of_a_cut() {
        let (mut reference, mut lines, cuts) = edited_dialogue(&[5., 0., -2.], 1.);
        let cut = cuts[0];
        let time = f64::from(reference[cut - 1]) * 0.001;
        lines[cut - 1] = Cue {
            start: time - 5.,
            end: time - 4.7,
        };
        lines[cut] = Cue {
            start: time + 0.34,
            end: time + 1.08,
        };
        reference[cut - 1] += 170;
        reference.remove(cut);
        assert!(matches!(
            analyze(&lines, &[reference]),
            Alignment::Unmatched
        ));
    }

    #[test]
    fn complementary_indexes_recover_a_single_clock_with_separate_gaps() {
        let full = dialogue(1777);
        let mut first = full.clone();
        let mut second = full.clone();
        first.drain(120..127);
        second.drain(980..987);
        for clock in [
            Timing {
                rate: 1.001,
                offset: 1.5,
            },
            Timing {
                rate: 1.,
                offset: 0.19,
            },
        ] {
            let source = external(&full, clock);
            let tracks = [first.clone(), second.clone()];
            for track in &tracks {
                assert!(matches!(
                    analyze(&source, std::slice::from_ref(track)),
                    Alignment::Unmatched
                ));
            }
            let actual = estimate(&source, &tracks).expect("one verified clock");
            if clock.rate == 1. {
                assert_eq!(actual, Timing::default());
            } else {
                assert_eq!(actual.rate, clock.rate);
                assert!((actual.offset - clock.offset).abs() < 0.03);
            }
            let mut stray = second.clone();
            stray[123] += 800;
            assert!(!matches!(
                analyze(&source, &[first.clone(), stray]),
                Alignment::Verified(_)
            ));
        }
    }

    #[test]
    fn merged_clock_screen_allows_missing_opening_lines_and_near_limit_offsets() {
        let full = dialogue(1777);
        let mut first = full[2..].to_vec();
        let mut second = first.clone();
        first.drain(120..127);
        second.drain(980..987);
        let tracks = [first, second];
        for offset in [-11.98, 11.98] {
            let clock = Timing {
                rate: 1.001,
                offset,
            };
            let source = external(&full, clock);
            let actual = estimate(&source, &tracks).expect("two missing opening stamps");
            assert_eq!(actual.rate, clock.rate);
            assert!((actual.offset - offset).abs() < 0.03);
        }
    }

    #[test]
    fn a_short_third_index_does_not_veto_complementary_tracks() {
        let (reference, lines, cuts) = edited_dialogue(&[1., -4., 2., -2.], 1.);
        let mut tracks: Vec<Vec<_>> = cuts
            .iter()
            .take(2)
            .map(|&skip| {
                reference
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != skip && i % 12 != 5)
                    .map(|(_, time)| *time)
                    .collect()
            })
            .collect();
        tracks.push(reference[..80].to_vec());
        for _ in 0..3 {
            let Alignment::Verified(parts) = analyze(&lines, &tracks) else {
                panic!("short index cannot contribute evidence")
            };
            assert_eq!(parts.len(), 4);
            tracks.rotate_left(1);
        }
        let mut other = reference;
        other[8] += 800;
        other.remove(cuts[2]);
        assert!(matches!(
            analyze(&lines, std::slice::from_ref(&other)),
            Alignment::Unmatched
        ));
        tracks[2] = other;
        assert!(!matches!(analyze(&lines, &tracks), Alignment::Verified(_)));
    }

    #[test]
    fn almost_simultaneous_lines_cannot_share_a_stamp_at_an_edit() {
        let (mut reference, mut lines, cuts) = edited_dialogue(&[0., 5., -2.], 1.);
        let cut = cuts[0];
        let last = f64::from(reference[cut - 1]) * 0.001;
        lines[cut - 1] = Cue {
            start: last,
            end: last + 1.,
        };
        lines[cut] = Cue {
            start: last + 0.08,
            end: last + 1.08,
        };
        reference.remove(cut);
        assert!(matches!(
            analyze(&lines, &[reference]),
            Alignment::Unmatched
        ));
    }

    #[test]
    fn two_missing_lines_cannot_move_a_cut_to_an_accidental_match() {
        let (mut reference, mut lines, cuts) = edited_dialogue(&[0., -7.6, 1.], 1.);
        let cut = cuts[1];
        // The last real line also matches an earlier line on the next clock.
        let last = reference[cut - 1];
        let first = last - 8_600;
        reference[cut - 3] = first;
        reference[cut - 2] = first + 3600;
        for i in cut - 3..cut {
            lines[i].start = f64::from(reference[i]) * 0.001 + 7.6;
            lines[i].end = lines[i].start + 1.;
        }
        lines[cut - 1].start += 0.1;
        reference.drain(cut - 3..cut - 1);
        assert!(lines.windows(2).all(|p| p[0].end < p[1].start));
        assert!(!matches!(
            analyze(&lines, &[reference]),
            Alignment::Verified(_)
        ));
    }

    #[test]
    fn refuses_all_sections_if_one_edit_is_unverified_or_overlaps() {
        let (mut ambiguous, lines, joins) = edited_dialogue(&[0., 4.5, 0.], 1.);
        assert!(matches!(
            analyze(&lines, std::slice::from_ref(&ambiguous)),
            Alignment::Verified(_)
        ));
        let after = joins[1];
        ambiguous[after + 1] = ambiguous[after] + 4671;
        assert!(error_ms(lines[after].start + 4.5, &ambiguous) < 300.);
        assert!(!matches!(
            analyze(&lines, &[ambiguous]),
            Alignment::Verified(_)
        ));

        let (times, source, cuts) = edited_dialogue(&[1., -4., 2., -2.], 1.);
        for &cut in &cuts {
            let mut missing = times.clone();
            missing.remove(cut);
            assert!(!matches!(
                analyze(&source, &[missing]),
                Alignment::Verified(_)
            ));
            let mut overlap = source.clone();
            overlap[cut - 1].end = overlap[cut].start + 0.5;
            assert!(!matches!(
                analyze(&overlap, std::slice::from_ref(&times)),
                Alignment::Verified(_)
            ));
        }
        let mut conflicting = times.clone();
        for stamp in &mut conflicting[cuts[0]..cuts[1]] {
            *stamp += 1700;
        }
        assert!(matches!(
            analyze(&source, &[times, conflicting]),
            Alignment::Insufficient
        ));
    }

    #[test]
    fn distinguishes_already_aligned_from_missing_or_incompatible_dialogue() {
        let track = dialogue(1777);
        let source = external(&track, Timing::default());
        assert_eq!(
            estimate(&source, std::slice::from_ref(&track)),
            Some(Timing::default())
        );
        assert!(matches!(analyze(&source, &[]), Alignment::Insufficient));
        assert!(matches!(
            analyze(&source, &[dialogue(844)]),
            Alignment::Unmatched
        ));
        assert!(matches!(
            analyze(&source, &[track[..40].to_vec()]),
            Alignment::Insufficient
        ));
    }

    #[test]
    fn keeps_boundary_lines_when_reopening_saved_sections() {
        for n in 0..1000 {
            let time = (n as f64) * 5.213 + 45.17;
            let cue = Cue {
                start: time,
                end: time + 1.,
            };
            let part = section(&[cue], Timing::default()).unwrap();
            let saved = serde_json::to_string(&part).unwrap();
            let restored: TimingSection = serde_json::from_str(&saved).unwrap();
            assert!(restored.covers(time), "lost first line at {time}");
        }
    }

    #[test]
    fn gives_the_full_track_priority_over_a_weaker_clock_in_either_order() {
        let full = dialogue(1777);
        let source = external(
            &full,
            Timing {
                rate: 1.001,
                offset: 1.5,
            },
        );
        for delay in [300, 1200] {
            let partial: Vec<_> = full
                .iter()
                .enumerate()
                .filter(|(i, _)| i % 4 != 0)
                .map(|(_, t)| t + delay)
                .collect();
            for tracks in [[full.clone(), partial.clone()], [partial, full.clone()]] {
                let clock = estimate(&source, &tracks).expect("strong clock");
                assert!(
                    (clock.offset - 1.5).abs() < 0.03,
                    "offset: {}",
                    clock.offset
                );
            }
        }
    }

    fn dialogue(seed: u32) -> Vec<u32> {
        (0..1500u32)
            .map(|i| 20_000 + i * 4100 + (i.wrapping_mul(seed) ^ i.wrapping_mul(i + seed)) % 3301)
            .collect()
    }

    fn external(times: &[u32], clock: Timing) -> Vec<Cue> {
        times
            .iter()
            .enumerate()
            .map(|(i, &t)| {
                let jitter = ((i * 773) % 233) as f64 * 0.001 - 0.116;
                let start = clock.subtitle_time(f64::from(t) / 1000.) + jitter;
                Cue {
                    start,
                    end: start + 1.,
                }
            })
            .collect()
    }

    #[test]
    fn keeps_valid_offsets_at_the_histogram_edges() {
        let times = dialogue(1777);
        for offset in [-11.98, 11.98] {
            let clock = Timing {
                rate: 1.001,
                offset,
            };
            let source = external(&times, clock);
            let result = estimate(&source, std::slice::from_ref(&times)).unwrap();
            assert_eq!(result.rate, clock.rate);
            assert!((result.offset - offset).abs() < 0.03);
        }
    }

    #[test]
    fn tracks_both_directions_and_different_frame_rates_despite_missing_lines() {
        let times = dialogue(1777);
        let reference = times
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 6 != 1)
            .map(|(_, t)| *t)
            .collect();
        let other = dialogue(844);
        let tracks = [other, reference];
        for rate in RATES.into_iter().skip(1) {
            let clock = Timing { rate, offset: 0.36 };
            let source = external(&times, clock);
            let result = estimate(&source, &tracks).unwrap();
            assert_eq!(result.rate, rate);
            assert!((result.offset - clock.offset).abs() < 0.03);
            for t in [40., 2800., 5800.] {
                assert!((result.video_time(t) - clock.video_time(t)).abs() < 0.03);
            }
        }
    }

    #[test]
    fn rejects_a_short_final_edit_even_when_the_rest_of_the_feature_agrees() {
        let times: Vec<_> = (0..600)
            .map(|i| 20000 + i * 10200 + (i * 102031) % 6919)
            .collect();
        let mut source = external(
            &times,
            Timing {
                rate: 1000. / 1001.,
                offset: 0.34,
            },
        );
        for (line, t) in source[550..].iter_mut().zip(&times[550..]) {
            line.start = f64::from(*t) * 0.001;
        }
        assert!(!matches!(
            analyze(&source, &[times]),
            Alignment::Verified(_)
        ));
    }

    #[test]
    fn equally_spaced_cues_cannot_distinguish_which_line_is_first() {
        let times: Vec<_> = (0..400).map(|i| i * 3000 + 20000).collect();
        let source = external(
            &times,
            Timing {
                rate: 1.001,
                offset: 0.36,
            },
        );
        assert!(!matches!(
            analyze(&source, &[times]),
            Alignment::Verified(_)
        ));
    }

    #[test]
    fn corrects_fixed_delay_and_rejects_unrelated_or_ambiguous_tracks() {
        let times = dialogue(1777);
        let same = std::slice::from_ref(&times);
        let mut source = external(
            &times,
            Timing {
                rate: 1.,
                offset: 0.8,
            },
        );
        let clock = estimate(&source, same).expect("fixed offset");
        assert_eq!(clock.rate, 1.);
        assert!((clock.offset - 0.8).abs() < 0.03);
        source = external(
            &times,
            Timing {
                rate: 1.001,
                offset: -2.3,
            },
        );
        assert!(matches!(
            analyze(&source, &[dialogue(844)]),
            Alignment::Unmatched
        ));
        assert!(matches!(
            analyze(&source[..50], same),
            Alignment::Insufficient
        ));
        let mut other = times.clone();
        for t in &mut other {
            *t += 1200;
        }
        assert!(matches!(
            analyze(&source, &[times.clone(), other]),
            Alignment::Insufficient
        ));
        for cue in &mut source[1100..] {
            cue.start += 2.;
        }
        assert!(matches!(analyze(&source, same), Alignment::Insufficient));
    }
}
