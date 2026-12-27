//! How loud a voice looks on screen: the pill, Home and the level meters.

/// Below this a room is quiet and the line stays flat.
const QUIET_DB: f32 = -54.0;
/// From here on the line is at its full height.
const LOUD_DB: f32 = -14.0;

/// Turns the average strength of a piece of sound (RMS, 0 to 1) into a height
/// from 0 to 1. It counts in decibels, like an ear does. Microphones differ a
/// lot: normal talking is only about 0.03 on a Bluetooth headset, and a whisper
/// 0.008. Both have to be easy to see.
pub fn shown(rms: f32) -> f32 {
    if rms > 0.0 {
        ((20.0 * rms.log10() - QUIET_DB) / (LOUD_DB - QUIET_DB)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strengths measured on a Bluetooth headset.
    #[test]
    fn talking_and_whispering_are_easy_to_see() {
        assert!(shown(0.028) > 0.5, "talking {}", shown(0.028));
        assert!(shown(0.008) > 0.25, "whispering {}", shown(0.008));
        assert!(shown(0.1) < 1.0, "a loud word still has room above it");
    }

    #[test]
    fn silence_and_a_quiet_room_stay_flat() {
        for rms in [0.0, 0.000_05, 0.001, -1.0, f32::NAN] {
            assert_eq!(shown(rms), 0.0, "{rms}");
        }
    }

    #[test]
    fn louder_is_never_lower_and_it_ends_at_one() {
        let heights: Vec<f32> = (0..=1000).map(|step| shown(step as f32 / 1000.0)).collect();
        assert!(heights.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(heights[1000], 1.0);
    }
}
