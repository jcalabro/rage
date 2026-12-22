//! Every number the search can be tuned by, and every switch that turns a technique off.
//!
//! In the play build each one is a constant. With the `tune` feature each is an atomic that UCI
//! options can change, so one binary can play any combination of patches.

#[cfg(feature = "tune")]
use core::sync::atomic::{AtomicI32, Ordering};

/// A parameter of a tuning build.
#[cfg(feature = "tune")]
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub default: i32,
    pub min: i32,
    pub max: i32,
    /// Where the current value lives; use [`Param::set`] to keep it in range.
    pub value: &'static AtomicI32,
}

#[cfg(feature = "tune")]
impl Param {
    #[must_use]
    pub fn get(&self) -> i32 {
        self.value.load(Ordering::Relaxed)
    }

    /// Changes the value, pulled into range.
    pub fn set(&self, value: i32) {
        self.value
            .store(value.clamp(self.min, self.max), Ordering::Relaxed);
    }
}

/// Finds a parameter by its name.
#[cfg(feature = "tune")]
#[must_use]
pub fn find(name: &[u8]) -> Option<&'static Param> {
    ALL.iter()
        .find(|p| p.name.as_bytes().eq_ignore_ascii_case(name))
}

macro_rules! params {
    ($($(#[$doc:meta])* $name:ident = $default:literal in $min:literal..=$max:literal;)*) => {
        $(
            $(#[$doc])*
            #[cfg(not(feature = "tune"))]
            #[inline]
            pub(crate) const fn $name() -> i32 {
                $default
            }

            $(#[$doc])*
            #[cfg(feature = "tune")]
            #[inline]
            pub(crate) fn $name() -> i32 {
                values::$name.load(Ordering::Relaxed)
            }
        )*

        #[cfg(feature = "tune")]
        #[expect(non_upper_case_globals, reason = "named after the functions that read them")]
        mod values {
            use super::AtomicI32;
            $(pub(super) static $name: AtomicI32 = AtomicI32::new($default);)*
        }

        /// Every parameter.
        #[cfg(feature = "tune")]
        pub static ALL: &[Param] = &[
            $(Param {
                name: stringify!($name),
                default: $default,
                min: $min,
                max: $max,
                value: &values::$name,
            },)*
        ];
    };
}

params! {
    // Switches. One means on.
    /// Return early when the hash table already answers the question.
    use_hash_cutoffs = 1 in 0..=1;
    /// Try the hash table's move first.
    use_hash_move = 1 in 0..=1;
    /// Search a narrow window around the last score.
    use_aspiration = 1 in 0..=1;
    use_null_move = 1 in 0..=1;
    /// Search late moves less deeply.
    use_reductions = 1 in 0..=1;
    /// Trust a static evaluation far above beta.
    use_static_cutoff = 1 in 0..=1;
    /// Stop looking at quiet moves after enough of them.
    use_move_count = 1 in 0..=1;
    /// Skip moves that lose material.
    use_exchange = 1 in 0..=1;
    use_quiescence_exchange = 1 in 0..=1;
    use_quiet_history = 1 in 0..=1;
    use_continuation = 1 in 0..=1;
    use_capture_history = 1 in 0..=1;
    use_history_pruning = 1 in 0..=1;
    /// Search a move deeper when every alternative is clearly worse.
    use_singular = 1 in 0..=1;
    /// Correct the evaluation by how wrong it was in similar positions.
    use_correction = 1 in 0..=1;
    use_improving = 1 in 0..=1;
    /// Adapt the thinking time to how settled the best move is.
    use_soft_time = 1 in 0..=1;

    aspiration_window = 14 in 5..=60;
    aspiration_grow = 50 in 10..=200;

    static_cutoff_depth = 9 in 4..=14;
    static_cutoff_margin = 78 in 30..=160;
    static_cutoff_improving = 60 in 0..=160;

    null_depth = 3 in 1..=6;
    null_base = 4 in 2..=7;
    null_divisor = 4 in 2..=8;
    null_eval_divisor = 190 in 80..=400;
    null_eval_max = 3 in 1..=6;
    null_verify_depth = 14 in 8..=30;

    move_count_base = 3 in 1..=10;
    move_count_scale = 100 in 40..=200;

    history_pruning_depth = 5 in 1..=9;
    history_pruning_margin = 2900 in 500..=8000;

    exchange_quiet_margin = 26 in 5..=80;
    exchange_noisy_margin = 95 in 30..=200;
    exchange_depth = 9 in 4..=14;

    singular_depth = 7 in 4..=12;
    singular_margin = 32 in 8..=96;
    singular_double_margin = 20 in 0..=80;

    // Reductions are in 1024ths of a ply.
    reduction_base = 800 in 0..=2500;
    reduction_scale = 420 in 150..=900;
    reduction_not_pv = 1024 in 0..=3000;
    reduction_cut_node = 1500 in 0..=4000;
    reduction_not_improving = 700 in 0..=3000;
    reduction_check = 900 in 0..=3000;
    reduction_hash_pv = 900 in 0..=3000;
    reduction_hash_capture = 800 in 0..=3000;
    reduction_history = 1300 in 0..=4000;
    reduction_noisy = 700 in 0..=2500;
    reduction_deeper = 45 in 10..=200;

    history_bonus = 170 in 30..=400;
    history_bonus_base = 60 in 0..=300;
    history_bonus_max = 1700 in 500..=4000;

    correction_pawn = 64 in 0..=200;
    correction_pieces = 56 in 0..=200;
    correction_minor = 48 in 0..=200;
    correction_previous = 48 in 0..=200;

    // Thinking time, in thousandths.
    time_share = 45 in 15..=120;
    time_increment = 750 in 300..=1000;
    time_hard = 4500 in 1500..=9000;
    time_most = 700 in 300..=900;
    time_stability = 90 in 0..=200;
    time_effort = 1500 in 500..=2500;
}
