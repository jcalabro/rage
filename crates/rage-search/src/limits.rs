use crate::params as p;

const NANOS_PER_MILLI: u64 = 1_000_000;

/// How long to think, in nanoseconds since the search was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Do not start another iteration after this, give or take how settled the search is.
    pub soft: u64,
    /// Stop here no matter what.
    pub hard: u64,
    /// If the search has not stopped by now, somebody else has to answer for it: any later and
    /// the game is lost.
    pub latest: u64,
    /// Whether `soft` may be stretched and shrunk.
    pub flexible: bool,
}

impl Clock {
    /// No limit on time.
    pub const UNLIMITED: Self = Self {
        soft: u64::MAX,
        hard: u64::MAX,
        latest: u64::MAX,
        flexible: false,
    };

    /// Exactly this long, less the time it takes to get the move out.
    #[must_use]
    pub const fn fixed(millis: i64, overhead: i64) -> Self {
        let nanos = to_nanos(millis.saturating_sub(overhead));
        Self {
            soft: nanos,
            hard: nanos,
            latest: latest(millis, overhead, nanos),
            flexible: false,
        }
    }

    /// A share of the clock. Works for sudden death, increments and moves to go, and never plans
    /// to use time that is not there: with nothing left it asks for an immediate move.
    #[must_use]
    pub fn share(remaining: i64, increment: i64, moves_to_go: Option<u32>, overhead: i64) -> Self {
        let left = remaining.saturating_sub(overhead).max(0);
        // Clocks beyond a month only occur by mistake; the cap keeps the arithmetic safe.
        let left = left.min(1 << 32);
        let increment = increment.clamp(0, 1 << 32);
        let share = moves_to_go.map_or_else(
            || left * i64::from(p::time_share()) / 1000,
            |moves| {
                let moves = i64::from(moves.clamp(1, 40));
                left / moves
                    .max(1000 / i64::from(p::time_share()).max(1))
                    .min(moves + 1)
            },
        );
        let soft = share + increment * i64::from(p::time_increment()) / 1000;
        // Other programs can take the processor away for a few hundredths of a second. With a
        // reserve that costs nothing; without one it loses the game.
        let reserve = overhead.max(0).saturating_mul(2);
        let spare = left.saturating_sub(reserve).max(left / 4);
        let most = match moves_to_go {
            Some(1) => left * 9 / 10,
            _ => spare * i64::from(p::time_most()) / 1000,
        };
        let hard = (soft * i64::from(p::time_hard()) / 1000).min(most);
        Self {
            soft: to_nanos(soft.min(most)),
            hard: to_nanos(hard),
            latest: latest(remaining, overhead, to_nanos(hard)),
            flexible: true,
        }
    }
}

/// Some of the overhead goes into sending the move, so half of it has to be left. A search that
/// is a little late gets a chance to end by itself.
const fn latest(remaining: i64, overhead: i64, hard: u64) -> u64 {
    let end = to_nanos(remaining.saturating_sub(overhead / 2));
    let usual = hard.saturating_add(hard / 8 + 20 * NANOS_PER_MILLI);
    let soonest = hard.saturating_add(NANOS_PER_MILLI);
    if end < soonest {
        soonest
    } else if end < usual {
        end
    } else {
        usual
    }
}

const fn to_nanos(millis: i64) -> u64 {
    if millis <= 0 {
        0
    } else {
        millis.cast_unsigned().saturating_mul(NANOS_PER_MILLI)
    }
}

/// When a search has to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub clock: Clock,
    pub depth: i32,
    pub nodes: u64,
    /// Stop once a mate in this many moves has been found.
    pub mate: Option<i32>,
}

impl Limits {
    pub const NONE: Self = Self {
        clock: Clock::UNLIMITED,
        depth: i32::MAX,
        nodes: u64::MAX,
        mate: None,
    };
}
