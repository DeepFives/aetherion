//! Audio thread setup: cpal stream initialisation and the real-time callback.
//!
//! The audio callback is the only place that touches the cpal stream.  It has
//! zero allocations, zero locks, and zero prints (ADR-0001).

pub mod dsp;

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Stream,
};
use rtrb::Consumer;

use crate::state::AudioCommand;
use dsp::VoicePool;

/// Start a cpal output stream and return it (caller must keep it alive).
///
/// `consumer` is the receiving end of the main→audio rtrb ring buffer.
/// The stream starts playing immediately.
///
/// Returns `None` when no output device is available (graceful headless
/// operation for CI environments).
pub fn start_audio_stream(mut consumer: Consumer<AudioCommand>) -> Option<Stream> {
    let host = cpal::default_host();
    let device = host.default_output_device()?;

    let supported = device.default_output_config().ok()?;
    let sample_rate = supported.sample_rate().0 as f32;
    let channels = supported.channels() as usize;

    let mut pool = VoicePool::new(sample_rate);

    let stream = device
        .build_output_stream(
            &supported.into(),
            move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                // ── REAL-TIME CALLBACK ──────────────────────────────────────
                // ADR-0001: zero allocations, zero locks, zero prints here.

                // Drain all pending commands from the ring buffer.
                while let Ok(cmd) = consumer.pop() {
                    match cmd {
                        AudioCommand::TriggerNote {
                            freq_hz,
                            velocity,
                            pan,
                            timbre,
                            release_secs,
                        } => {
                            pool.trigger(freq_hz, velocity, pan, timbre, release_secs);
                        }
                        AudioCommand::UpdateParams {
                            filter_cutoff,
                            delay_feedback,
                            master_gain,
                        } => {
                            pool.update_params(filter_cutoff, delay_feedback, master_gain);
                        }
                    }
                }

                // Fill the output buffer (stereo interleaved: L R L R …).
                let frames = data.len() / channels;
                for frame_idx in 0..frames {
                    let (left, right) = pool.tick_stereo();
                    if channels >= 2 {
                        data[frame_idx * channels] = left;
                        data[frame_idx * channels + 1] = right;
                        // Any extra channels (surround) get silence.
                        for ch in 2..channels {
                            data[frame_idx * channels + ch] = 0.0;
                        }
                    } else {
                        // Mono fallback: mix both sides.
                        data[frame_idx] = (left + right) * 0.5;
                    }
                }
            },
            |err| {
                // Stream errors are reported to stderr; this is the error
                // callback, not the audio callback — no RT-safety requirement.
                eprintln!("cpal stream error: {err}");
            },
            None,
        )
        .ok()?;

    stream.play().ok()?;
    Some(stream)
}
