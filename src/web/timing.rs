use crate::sync::{self, AudioSample, Cue, Timing, TimingPoint, TimingSection};
use js_sys::{Function, Reflect};
use std::collections::VecDeque;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AnalyserNode, AudioContext, AudioContextState, HtmlVideoElement, MediaStream, MediaStreamTrack,
};

const WINDOW_SECONDS: f64 = 64.;
const RECHECK_SECONDS: f64 = 12.;

pub(super) fn native_webos() -> bool {
    web_sys::window().is_some_and(|window| {
        ["webOSSystem", "PalmSystem"].iter().any(|name| {
            Reflect::get(window.as_ref(), &JsValue::from_str(name))
                .is_ok_and(|value| value.is_object())
        })
    })
}

pub struct AudioSync {
    context: AudioContext,
    audio: MediaStream,
    track: MediaStreamTrack,
    analyser: AnalyserNode,
    cues: Vec<Cue>,
    scaled_cues: Vec<Cue>,
    cue_rate: f64,
    points: VecDeque<TimingPoint>,
    samples: VecDeque<AudioSample>,
    last_check: f64,
    pending_cut: Option<TimingSection>,
    bins: [u8; 512],
    sample_interval: Option<i32>,
    on_sample: Closure<dyn FnMut()>,
}

pub enum Adjustment {
    Clock(Timing),
    Section(TimingSection),
}

impl AudioSync {
    pub fn start(
        video: &HtmlVideoElement,
        cues: Vec<Cue>,
        sample: impl FnMut() + 'static,
    ) -> Result<Self, JsValue> {
        meaningful(&cues)?;
        let method: Function =
            Reflect::get(video, &JsValue::from_str("captureStream"))?.dyn_into()?;
        let stream: MediaStream = method.call0(video)?.dyn_into()?;
        for video_track in stream
            .get_video_tracks()
            .iter()
            .filter_map(|track| track.dyn_into::<MediaStreamTrack>().ok())
        {
            video_track.stop();
        }
        let tracks = stream.get_audio_tracks();
        let opened = (|| {
            let track: MediaStreamTrack = tracks.get(0).dyn_into()?;
            let audio = MediaStream::new_with_tracks(&tracks)?;
            Ok::<_, JsValue>((track, audio, AudioContext::new()?))
        })();
        let (track, audio, context) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                stop_tracks(&stream);
                return Err(error);
            }
        };
        let analyser = match connect(&context, &audio) {
            Ok(analyser) => analyser,
            Err(error) => {
                quiet(context.close());
                stop_tracks(&audio);
                return Err(error);
            }
        };
        quiet(context.resume());
        let mut sync = Self {
            context,
            audio,
            track,
            analyser,
            cues,
            scaled_cues: Vec::new(),
            cue_rate: 1.,
            points: VecDeque::with_capacity(3),
            samples: VecDeque::with_capacity(650),
            last_check: video.current_time(),
            pending_cut: None,
            bins: [0; 512],
            sample_interval: None,
            on_sample: Closure::new(sample),
        };
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        sync.sample_interval = Some(
            window.set_interval_with_callback_and_timeout_and_arguments_0(
                sync.on_sample.as_ref().unchecked_ref(),
                100,
            )?,
        );
        Ok(sync)
    }

    pub fn skip(&mut self, time: f64) {
        self.samples.clear();
        self.points.clear();
        self.last_check = time;
        self.pending_cut = None;
    }

    pub fn available(&self) -> bool {
        self.context.state() == AudioContextState::Running && !self.track.muted()
    }

    pub fn sample(
        &mut self,
        time: f64,
        timing: Timing,
        sections: &[TimingSection],
    ) -> Option<Option<Adjustment>> {
        if !time.is_finite() {
            return None;
        }
        if let Some(previous) = self.samples.back() {
            if time < previous.time || time - previous.time > 1.25 {
                self.skip(time);
            } else if time - previous.time < 0.055 {
                return None;
            }
        }
        self.analyser.get_byte_frequency_data(&mut self.bins);
        let hz_per_bin = f64::from(self.context.sample_rate()) / 1024.;
        let first = (170. / hz_per_bin).ceil() as usize;
        let last = ((3800. / hz_per_bin).floor() as usize).min(self.bins.len() - 1);
        let band = self.bins.get(first..=last)?;
        let energy = f64::from(band.iter().copied().max()?) / 255.;
        self.samples.push_back(AudioSample { time, energy });
        while self
            .samples
            .front()
            .is_some_and(|sample| time - sample.time > WINDOW_SECONDS)
        {
            self.samples.pop_front();
        }
        if time - self.last_check < RECHECK_SECONDS || time - self.samples.front()?.time < 36. {
            return None;
        }
        self.last_check = time;
        if timing.rate != self.cue_rate {
            self.cue_rate = timing.rate;
            self.scaled_cues.clear();
            if self.cue_rate != 1. {
                self.scaled_cues.extend(self.cues.iter().map(|cue| Cue {
                    start: cue.start * self.cue_rate,
                    end: cue.end * self.cue_rate,
                }));
            }
        }
        let center = (self.samples.front()?.time + time) * 0.5;
        let cues = if self.cue_rate == 1. {
            &self.cues
        } else {
            &self.scaled_cues
        };
        let samples = self.samples.make_contiguous();
        let known = sections
            .iter()
            .find(|section| section.video_range().contains(&center));
        let alignment = sync::align(cues, samples, timing.offset);
        if alignment.is_none() || known.is_some() {
            let cut = known
                .filter(|section| section.clock.rate == timing.rate)
                .and_then(|section| sync::align(cues, samples, section.clock.offset))
                .or_else(|| sync::align_after_cut(cues, samples, timing.offset));
            if let Some(alignment) = cut {
                let clock = Timing {
                    offset: alignment.offset,
                    ..timing
                };
                if clock != clock.bounded() {
                    self.pending_cut = None;
                    return Some(None);
                }
                let section = TimingSection {
                    from: clock.subtitle_time(samples.first()?.time).max(0.),
                    until: clock.subtitle_time(time),
                    clock,
                };
                let confirmed = self
                    .pending_cut
                    .and_then(|pending| pending.consecutive(section));
                self.pending_cut = Some(section);
                self.points.clear();
                return Some(confirmed.map(Adjustment::Section));
            }
        }
        self.pending_cut = None;
        if self
            .points
            .back()
            .is_none_or(|previous| center - previous.video >= WINDOW_SECONDS)
            && let Some(point) = sync::measure_point(cues, samples, timing, alignment)
        {
            if self.points.len() == 3 {
                self.points.pop_front();
            }
            self.points.push_back(point);
            if self.points.len() == 3
                && let Some(fit) =
                    sync::fit_rate([self.points[0], self.points[1], self.points[2]], timing)
            {
                return Some(Some(Adjustment::Clock(fit)));
            }
        }
        Some(alignment.map(|alignment| {
            Adjustment::Clock(
                Timing {
                    offset: alignment.offset,
                    ..timing
                }
                .bounded(),
            )
        }))
    }
}

impl Drop for AudioSync {
    fn drop(&mut self) {
        if let Some(interval) = self.sample_interval
            && let Some(window) = web_sys::window()
        {
            window.clear_interval_with_handle(interval);
        }
        stop_tracks(&self.audio);
        quiet(self.context.close());
    }
}

fn meaningful(cues: &[Cue]) -> Result<(), JsValue> {
    if cues.len() < 8 {
        return Err(JsValue::from_str("Te weinig ondertitelregels"));
    }
    Ok(())
}

fn connect(context: &AudioContext, stream: &MediaStream) -> Result<AnalyserNode, JsValue> {
    let source = context.create_media_stream_source(stream)?;
    let analyser = context.create_analyser()?;
    analyser.set_fft_size(1024);
    analyser.set_smoothing_time_constant(0.2);
    analyser.set_min_decibels(-90.);
    analyser.set_max_decibels(-20.);
    let silent = context.create_gain()?;
    silent.gain().set_value(0.);
    source.connect_with_audio_node(&analyser)?;
    analyser.connect_with_audio_node(&silent)?;
    silent.connect_with_audio_node(&context.destination())?;
    Ok(analyser)
}

fn stop_tracks(stream: &MediaStream) {
    for track in stream
        .get_audio_tracks()
        .iter()
        .filter_map(|track| track.dyn_into::<MediaStreamTrack>().ok())
    {
        track.stop();
    }
}

fn quiet(promise: Result<js_sys::Promise, JsValue>) {
    if let Ok(promise) = promise {
        spawn_local(async move {
            let _ = JsFuture::from(promise).await;
        });
    }
}
