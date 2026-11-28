/// Commands the main thread sends to the audio thread via the rtrb ring buffer.
///
/// Per the GLOSSARY and ADR-0001: `TriggerNote` and `UpdateParams` are the two
/// variants that form the complete command surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioCommand {
    /// Ask the audio thread to start a new voice at the given frequency and velocity.
    TriggerNote {
        /// Frequency in Hz.
        freq_hz: f32,
        /// Normalised velocity 0.0–1.0.
        velocity: f32,
        /// Stereo pan position −1.0 (hard left) … 0.0 (centre) … +1.0 (hard right).
        pan: f32,
        /// Oscillator character 0.0 (pure sine) … 1.0 (pure triangle).
        timbre: f32,
        /// ADSR release time in seconds.
        ///
        /// Use `RESONATOR_RELEASE_SECS` (2.0 s) for Resonators and
        /// `SUB_ANCHOR_RELEASE_SECS` (3.0 s) for Sub-Anchors.
        release_secs: f32,
    },
    /// Update global synthesis parameters.
    ///
    /// All three parameters are live: `filter_cutoff` drives the per-voice
    /// SVF low-pass (Depth slider); `delay_feedback` drives the stereo
    /// ping-pong delay (Space slider); `master_gain` scales the final output.
    UpdateParams {
        /// SVF low-pass cutoff frequency in Hz (Depth slider).
        filter_cutoff: f32,
        /// Ping-pong delay feedback 0.0–1.0 (Space slider).
        delay_feedback: f32,
        /// Master output gain scalar (applied to every output frame).
        master_gain: f32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AudioCommand::TriggerNote carries all five fields: freq_hz, velocity, pan, timbre,
    /// release_secs.
    #[test]
    fn trigger_note_stores_fields() {
        let cmd = AudioCommand::TriggerNote {
            freq_hz: 440.0,
            velocity: 0.8,
            pan: -0.5,
            timbre: 0.3,
            release_secs: 2.0,
        };
        match cmd {
            AudioCommand::TriggerNote {
                freq_hz,
                velocity,
                pan,
                timbre,
                release_secs,
            } => {
                assert_eq!(freq_hz, 440.0_f32);
                assert_eq!(velocity, 0.8_f32);
                assert_eq!(pan, -0.5_f32);
                assert_eq!(timbre, 0.3_f32);
                assert_eq!(release_secs, 2.0_f32);
            }
            _ => panic!("wrong variant"),
        }
    }

    /// AudioCommand::UpdateParams carries filter_cutoff, delay_feedback, master_gain.
    #[test]
    fn update_params_stores_fields() {
        let cmd = AudioCommand::UpdateParams {
            filter_cutoff: 800.0,
            delay_feedback: 0.4,
            master_gain: 0.75,
        };
        match cmd {
            AudioCommand::UpdateParams {
                filter_cutoff,
                delay_feedback,
                master_gain,
            } => {
                assert_eq!(filter_cutoff, 800.0_f32);
                assert_eq!(delay_feedback, 0.4_f32);
                assert_eq!(master_gain, 0.75_f32);
            }
            _ => panic!("wrong variant"),
        }
    }

    /// AudioCommand is Copy — the audio callback can receive it without
    /// allocation or cloning.
    #[test]
    fn audio_command_is_copy() {
        let cmd = AudioCommand::TriggerNote {
            freq_hz: 220.0,
            velocity: 0.5,
            pan: 0.0,
            timbre: 0.0,
            release_secs: 2.0,
        };
        let _copy = cmd; // implicit copy
        let _ = cmd; // original still usable

        let params = AudioCommand::UpdateParams {
            filter_cutoff: 1000.0,
            delay_feedback: 0.5,
            master_gain: 1.0,
        };
        let _params_copy = params;
        let _ = params;
    }

    /// ring buffer drop-on-full: when the rtrb producer is full, push returns
    /// Err (the new command is dropped) and the existing items survive intact.
    ///
    /// This directly verifies the ADR-0001 requirement: "full ring drops the
    /// newest command rather than blocking".
    #[test]
    fn ring_buffer_drops_newest_when_full() {
        // Capacity of 2 makes it easy to fill without a loop.
        let (mut producer, mut consumer) = rtrb::RingBuffer::<AudioCommand>::new(2);

        let first = AudioCommand::TriggerNote {
            freq_hz: 100.0,
            velocity: 1.0,
            pan: 0.0,
            timbre: 0.0,
            release_secs: 2.0,
        };
        let second = AudioCommand::TriggerNote {
            freq_hz: 200.0,
            velocity: 1.0,
            pan: 0.0,
            timbre: 0.0,
            release_secs: 2.0,
        };
        let dropped = AudioCommand::TriggerNote {
            freq_hz: 300.0,
            velocity: 1.0,
            pan: 0.0,
            timbre: 0.0,
            release_secs: 2.0,
        };

        // Fill the ring.
        producer.push(first).expect("first should fit");
        producer.push(second).expect("second should fit");

        // Ring is now full; pushing the third must return Err (drop-on-full).
        let result = producer.push(dropped);
        assert!(
            result.is_err(),
            "push to a full ring must return Err (ADR-0001: drop newest)"
        );

        // The two items that were enqueued first survive unchanged.
        assert_eq!(consumer.pop().unwrap(), first);
        assert_eq!(consumer.pop().unwrap(), second);
        assert!(consumer.pop().is_err(), "ring should now be empty");
    }
}
