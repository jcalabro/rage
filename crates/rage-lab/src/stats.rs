//! What a match result means.
//!
//! Games are played in pairs with the same opening and colours reversed, and only pairs are
//! counted, because the two games of a pair are not independent. A pair scores 0 to 4 half
//! points. Strength differences are in normalised Elo: the difference in units of the noise of
//! one game, times 800 / ln 10. The test is the generalised sequential probability ratio test
//! described by Michel Van den Bergh, the same that Stockfish's fishtest documents; this is
//! our own implementation of the published mathematics.

use core::fmt::{self, Write as _};

use carbyne_math::libm::{exp, ln, log10, sqrt};
use rage_core::Text;

/// Normalised Elo per unit of (score - 1/2) / (standard deviation of one game).
const SCALE: f64 = 347.435_585_522_601_5;

/// How many pairs scored 0, 1, 2, 3 and 4 half points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Penta(pub [u32; 5]);

/// A strength difference with its 95 % error margin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub nelo: f64,
    pub nelo_margin: f64,
    pub elo: f64,
    pub elo_margin: f64,
}

/// The two hypotheses of a sequential test, in normalised Elo, and how often each may be
/// wrongly rejected.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub low: f64,
    pub high: f64,
    /// The chance to accept a change worth `low`.
    pub alpha: f64,
    /// The chance to reject a change worth `high`.
    pub beta: f64,
}

/// Where a sequential test stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Undecided,
    Accept,
    Reject,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Undecided => "undecided",
            Self::Accept => "accepted",
            Self::Reject => "rejected",
        })
    }
}

impl Bounds {
    /// The log-likelihood ratios at which the test ends: reject below the first, accept above
    /// the second.
    #[must_use]
    pub fn limits(&self) -> (f64, f64) {
        (
            ln(self.beta / (1.0 - self.alpha)),
            ln((1.0 - self.beta) / self.alpha),
        )
    }
}

/// Judges a result so far.
#[must_use]
pub fn decide(result: &Penta, bounds: &Bounds) -> Verdict {
    let ratio = result.log_ratio(bounds.low, bounds.high);
    let (reject, accept) = bounds.limits();
    if ratio >= accept {
        Verdict::Accept
    } else if ratio <= reject {
        Verdict::Reject
    } else {
        Verdict::Undecided
    }
}

const POINTS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

impl Penta {
    #[must_use]
    pub fn pairs(&self) -> u32 {
        self.0.iter().sum()
    }

    /// The counts as text, from pairs lost to pairs won.
    #[must_use]
    pub fn text(&self) -> Text<64> {
        let mut text = Text::new();
        let [a, b, c, d, e] = self.0;
        // Five numbers of ten digits fit.
        match write!(text, "[{a}, {b}, {c}, {d}, {e}]") {
            Ok(()) | Err(fmt::Error) => text,
        }
    }

    /// Counts a pair worth this many half points.
    pub fn add(&mut self, half_points: usize) {
        if let Some(count) = self.0.get_mut(half_points) {
            *count += 1;
        }
    }

    /// The mean score of a game and the variance of the mean score of a pair.
    #[must_use]
    pub fn moments(&self) -> (f64, f64) {
        moments(&self.shares(0.0))
    }

    /// The share of each outcome, after counting each `extra` times more.
    fn shares(&self, extra: f64) -> [f64; 5] {
        let counts = self.0.map(|n| f64::from(n) + extra);
        let total: f64 = counts.iter().sum();
        counts.map(|n| if total > 0.0 { n / total } else { 0.2 })
    }

    /// The strength difference this result suggests.
    #[must_use]
    pub fn estimate(&self) -> Estimate {
        let pairs = f64::from(self.pairs().max(1));
        // The tiny additions keep one-sided results finite.
        let (mean, variance) = moments(&self.shares(1e-3));
        let per_game = sqrt(2.0 * variance);
        let error = 1.959_964 * sqrt(variance / pairs);
        let elo = |score: f64| -400.0 * log10(1.0 / score.clamp(1e-6, 1.0 - 1e-6) - 1.0);
        Estimate {
            nelo: SCALE * (mean - 0.5) / per_game,
            nelo_margin: SCALE * 1.959_964 / sqrt(2.0 * pairs),
            elo: elo(mean),
            elo_margin: (elo(mean + error) - elo(mean - error)) / 2.0,
        }
    }

    /// The log-likelihood ratio between a true difference of `high` and one of `low`, each with
    /// the outcome shares that fit the result best among all shares with that difference.
    #[must_use]
    pub fn log_ratio(&self, low: f64, high: f64) -> f64 {
        let shares = self.shares(1e-3 / f64::from(self.pairs().max(1)));
        if self.pairs() == 0 {
            return 0.0;
        }
        let fit = |nelo: f64| best_fit(&shares, nelo * sqrt(2.0) / SCALE);
        let (worse, better) = (fit(low), fit(high));
        let mut sum = 0.0;
        for ((share, low), high) in shares.iter().zip(worse).zip(better) {
            sum += share * ln(high / low);
        }
        f64::from(self.pairs()) * sum
    }
}

fn moments(shares: &[f64; 5]) -> (f64, f64) {
    let mean: f64 = shares.iter().zip(POINTS).map(|(p, x)| p * x).sum();
    let variance: f64 = shares
        .iter()
        .zip(POINTS)
        .map(|(p, x)| p * (x - mean) * (x - mean))
        .sum();
    (mean, variance.max(1e-12))
}

/// The most likely true shares, given the observed ones, if the difference is `target`.
///
/// The mean then lies `target` standard deviations of a pair above one half. Found by repeatedly
/// solving the version of the problem in which that condition is linear.
fn best_fit(shares: &[f64; 5], target: f64) -> [f64; 5] {
    let mut fit = [0.2; 5];
    for _ in 0..30 {
        let (mean, variance) = moments(&fit);
        let deviation = sqrt(variance);
        let slope = POINTS.map(|x| {
            let z = (x - mean) / deviation;
            x - 0.5 - 0.5 * target * deviation * (1.0 + z * z)
        });
        let root = tilt(shares, &slope);
        let mut change: f64 = 0.0;
        for ((slot, share), slope) in fit.iter_mut().zip(shares).zip(slope) {
            let next = share / (1.0 + root * slope);
            change = change.max((next - *slot).abs());
            *slot = next;
        }
        if change < 1e-9 {
            break;
        }
    }
    fit
}

/// Solves `sum p s / (1 + x s) = 0` for x by halving the interval in which all terms are
/// positive.
fn tilt(shares: &[f64; 5], slope: &[f64; 5]) -> f64 {
    let least = slope.iter().copied().fold(f64::MAX, f64::min);
    let most = slope.iter().copied().fold(f64::MIN, f64::max);
    if least >= 0.0 || most <= 0.0 {
        return 0.0;
    }
    let (mut low, mut high) = (-1.0 / most, -1.0 / least);
    for _ in 0..60 {
        let middle = f64::midpoint(low, high);
        let sum: f64 = shares
            .iter()
            .zip(slope)
            .map(|(p, s)| p * s / (1.0 + middle * s))
            .sum();
        if sum > 0.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    f64::midpoint(low, high)
}

/// Outcome shares of pairs for a true normalised difference: a common shape for engine games,
/// tilted until it has the wanted mean.
#[must_use]
pub(crate) fn shares_for(nelo: f64) -> [f64; 5] {
    let shape = [0.015, 0.215, 0.54, 0.215, 0.015];
    let (mut low, mut high) = (-20.0, 20.0);
    let mut shares = shape;
    for _ in 0..60 {
        let tilt = f64::midpoint(low, high);
        let mut total = 0.0;
        for ((slot, p), x) in shares.iter_mut().zip(shape).zip(POINTS) {
            *slot = p * exp(tilt * (x - 0.5));
            total += *slot;
        }
        shares = shares.map(|p| p / total);
        let (mean, variance) = moments(&shares);
        if SCALE * (mean - 0.5) / sqrt(2.0 * variance) < nelo {
            low = tilt;
        } else {
            high = tilt;
        }
    }
    shares
}
