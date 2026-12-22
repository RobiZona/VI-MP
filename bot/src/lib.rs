//! Shared by the local SyncTest runner and the in-process network benchmark.
pub mod synctest;
pub mod suite;

/// A heading as it goes out: radians in [0, 2 pi), as the game gives its own. Snapshots carry a heading as a share of
/// 0..360, so a negative one came out as another angle: -pi arrived as 356.86, which is 5.0 rad and not 3.14.
pub fn wire_heading(radians: f32) -> f32 {
    let r = radians.rem_euclid(std::f32::consts::TAU);
    if r < std::f32::consts::TAU { r } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::wire_heading;
    use std::f32::consts::{FRAC_PI_2, PI, TAU};

    #[test]
    fn a_heading_never_goes_out_negative() {
        assert!((wire_heading(-PI) - PI).abs() < 1e-5);
        assert!((wire_heading(-FRAC_PI_2) - 1.5 * PI).abs() < 1e-5);
        assert_eq!(wire_heading(1.0), 1.0);
        for r in [-1e-9, -TAU, TAU, 0.0] {
            assert!((0.0..TAU).contains(&wire_heading(r)));
        }
    }
}
