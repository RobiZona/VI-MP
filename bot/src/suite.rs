//! Layouts relative to the field supplied by /synctest. Each bot has its own
//! single-lane field, so repeating a lane never widens the original row.
use crate::synctest::{suite_lanes, Field, Kind, START_M};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Suite { Mixed, Crowd, Traffic, Chase, Interaction, Dynamic }

impl std::str::FromStr for Suite {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "mixed" => Ok(Self::Mixed),
            "crowd" => Ok(Self::Crowd),
            "traffic" => Ok(Self::Traffic),
            "chase" => Ok(Self::Chase),
            "interaction" => Ok(Self::Interaction),
            "dynamic" => Ok(Self::Dynamic),
            _ => Err("expected mixed, crowd, traffic, chase, interaction or dynamic".into()),
        }
    }
}

impl Suite {
    pub fn kinds(self, n: usize) -> Vec<Kind> {
        use Kind::*;
        let cycle = match self {
            Self::Mixed => suite_lanes().collect(),
            Self::Crowd => vec![Walk, Run, Jump, RunJump, Turn, StopTurn, Sprint, Crouch],
            Self::Traffic => vec![Car, CarRide, Steer, Hazards, Ambulance, Doors, Lights, Park],
            Self::Chase => vec![Car],
            Self::Interaction => vec![Shoot, Melee, Turn, Jump],
            Self::Dynamic => vec![Sprint],
        };
        cycle.into_iter().cycle().take(n).collect()
    }

    pub fn field(self, i: usize, n: usize, mut f: Field) -> Field {
        if self == Self::Dynamic {
            // Face inward, sprint to an inner ring, turn and spread out again.
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            let mut lane = Field::new(f.origin, (-f.fwd[0]).atan2(f.fwd[1]) + a, 60.0, f.gap);
            for k in 0..2 {
                lane.origin[k] += 86.0 * f.fwd[k] - (78.0 + START_M) * lane.fwd[k];
            }
            return lane;
        }
        let (cols, dx, dy, length) = match self {
            Self::Traffic => (12, 5.0, 32.0, 20.0),
            Self::Chase => (16, 5.0, 72.0, 48.0),
            Self::Mixed => (12, 4.5, 20.0, 10.0),
            Self::Interaction => (12, 2.0, 10.0, 6.0),
            _ => (16, 1.8, 7.0, 5.0),
        };
        // Chase pairs share the same road and repeat the same drive/reverse cycle.
        let paired = self == Self::Chase;
        let slot = if paired { i / 2 } else { i };
        let width = cols.min(if paired { n.div_ceil(2) } else { n });
        let x = (slot % cols) as f32 * dx - (width - 1) as f32 * dx / 2.0;
        let y = (slot / cols) as f32 * dy + if paired && i % 2 == 0 { 12.0 } else { 0.0 };
        for k in 0..2 {
            f.origin[k] += x * f.right[k] + y * f.fwd[k];
        }
        f.length = length;
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_all_lanes_in_order() {
        let kinds = Suite::Mixed.kinds(64);
        assert_eq!(&kinds[..29], &kinds[29..58]);
        assert_eq!(kinds[..29], suite_lanes().collect::<Vec<_>>());
        assert!("unknown".parse::<Suite>().is_err());
    }

    #[test]
    fn pairs_follow_and_opposite_sprinters_converge() {
        let f = Field::new([0.0; 3], 0.0, 25.0, 3.0);
        let pair = |i| Suite::Chase.field(i, 64, f).origin;
        assert_eq!(pair(0)[1] - pair(1)[1], 12.0);
        assert_eq!(pair(0)[0], pair(1)[0]);
        let a = Suite::Dynamic.field(0, 64, f);
        let b = Suite::Dynamic.field(32, 64, f);
        let gap = |d: f32| b.origin[1] - a.origin[1] + (b.fwd[1] - a.fwd[1]) * (START_M + d);
        assert!(gap(0.0) > 50.0 && gap(a.length) < 50.0);
    }
}
