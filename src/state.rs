/// Commands the main thread sends to the audio thread via the rtrb ring buffer.
///
/// Per the GLOSSARY and ADR-0001: `TriggerNote` and `UpdateParams` are the two
/// variants. This ticket only delivers `TriggerNote`; `UpdateParams` is deferred.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioCommand {
    /// Ask the audio thread to start a new voice at the given frequency and velocity.
    ///
    /// Fields deliberately minimal for this tracer-bullet ticket.
    TriggerNote {
        /// Frequency in Hz.
        freq_hz: f32,
        /// Normalised velocity 0.0–1.0.
        velocity: f32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AudioCommand::TriggerNote carries freq_hz and velocity.
    #[test]
    fn trigger_note_stores_fields() {
        let cmd = AudioCommand::TriggerNote {
            freq_hz: 440.0,
            velocity: 0.8,
        };
        match cmd {
            AudioCommand::TriggerNote { freq_hz, velocity } => {
                assert_eq!(freq_hz, 440.0_f32);
                assert_eq!(velocity, 0.8_f32);
            }
        }
    }

    /// AudioCommand is Copy — the audio callback can receive it without
    /// allocation or cloning.
    #[test]
    fn audio_command_is_copy() {
        let cmd = AudioCommand::TriggerNote {
            freq_hz: 220.0,
            velocity: 0.5,
        };
        let _copy = cmd; // implicit copy
        let _ = cmd; // original still usable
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
        };
        let second = AudioCommand::TriggerNote {
            freq_hz: 200.0,
            velocity: 1.0,
        };
        let dropped = AudioCommand::TriggerNote {
            freq_hz: 300.0,
            velocity: 1.0,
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
