use core::fmt;

use rage_core::Text;

use crate::command::parse_int;

/// The most hash we accept, in mebibytes: 32 TiB, the same ceiling other engines advertise.
const MAX_HASH_MB: i64 = 32 << 20;
const MAX_THREADS: i64 = 1024;
const MAX_LINES: i64 = 256;
const MAX_OVERHEAD_MS: i64 = 5000;
/// The longest path an option may hold.
pub(crate) const MAX_PATH: usize = 1024;

/// Every option the engine has, with its current value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an independent UCI check box"
)]
pub struct Options {
    pub hash_mb: usize,
    pub threads: usize,
    pub multi_pv: usize,
    pub ponder: bool,
    pub move_overhead_ms: i64,
    pub chess960: bool,
    pub show_wdl: bool,
    pub analyse: bool,
    pub eval_file: Text<MAX_PATH>,
    pub syzygy_path: Text<MAX_PATH>,
    pub syzygy_probe_depth: i64,
    pub syzygy_probe_limit: i64,
    pub syzygy_fifty_moves: bool,
    pub own_book: bool,
    pub book_file: Text<MAX_PATH>,
}

/// What the caller has to do after an option was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing: the new value is read when it is needed.
    None,
    /// The hash or the number of threads changed.
    Resources,
    ClearHash,
    EvalFile,
    Syzygy,
    BookFile,
}

/// Why an option was not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionError {
    Unknown,
    /// The value is not of the right type, is out of range, or is too long.
    BadValue,
}

impl fmt::Display for OptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "no such option",
            Self::BadValue => "bad value for option",
        })
    }
}

impl core::error::Error for OptionError {}

impl Default for Options {
    fn default() -> Self {
        Self {
            hash_mb: 16,
            threads: 1,
            multi_pv: 1,
            ponder: false,
            move_overhead_ms: 10,
            chess960: false,
            show_wdl: false,
            analyse: false,
            eval_file: Text::new(),
            syzygy_path: Text::new(),
            syzygy_probe_depth: 1,
            syzygy_probe_limit: 7,
            syzygy_fifty_moves: true,
            own_book: false,
            book_file: Text::new(),
        }
    }
}

impl Options {
    /// Writes the option list of the `uci` reply.
    pub fn write_list<W: fmt::Write>(out: &mut W) -> fmt::Result {
        let o = Self::default();
        let mut spin = |name: &str, default: i64, min: i64, max: i64| {
            writeln!(
                out,
                "option name {name} type spin default {default} min {min} max {max}"
            )
        };
        spin("Hash", 16, 1, MAX_HASH_MB)?;
        spin("Threads", 1, 1, MAX_THREADS)?;
        spin("MultiPV", 1, 1, MAX_LINES)?;
        spin("Move Overhead", o.move_overhead_ms, 0, MAX_OVERHEAD_MS)?;
        spin("SyzygyProbeDepth", o.syzygy_probe_depth, 1, 100)?;
        spin("SyzygyProbeLimit", o.syzygy_probe_limit, 0, 7)?;
        let mut check = |name: &str, default: bool| {
            writeln!(out, "option name {name} type check default {default}")
        };
        check("Ponder", o.ponder)?;
        check("UCI_Chess960", o.chess960)?;
        check("UCI_ShowWDL", o.show_wdl)?;
        check("UCI_AnalyseMode", o.analyse)?;
        check("Syzygy50MoveRule", o.syzygy_fifty_moves)?;
        check("OwnBook", o.own_book)?;
        out.write_str("option name Clear Hash type button\n")?;
        out.write_str("option name EvalFile type string default <empty>\n")?;
        out.write_str("option name SyzygyPath type string default <empty>\n")?;
        out.write_str("option name BookFile type string default <empty>\n")
    }

    /// Sets one option. Names are matched without regard to case, as UCI requires. On an error
    /// nothing changes.
    pub fn set(&mut self, name: &[u8], value: &[u8]) -> Result<Change, OptionError> {
        let is = |known: &[u8]| name.eq_ignore_ascii_case(known);
        if is(b"Hash") {
            self.hash_mb = count(value, 1, MAX_HASH_MB)?;
            return Ok(Change::Resources);
        }
        if is(b"Threads") {
            self.threads = count(value, 1, MAX_THREADS)?;
            return Ok(Change::Resources);
        }
        if is(b"Clear Hash") {
            return Ok(Change::ClearHash);
        }
        if is(b"EvalFile") {
            self.eval_file = path(value)?;
            return Ok(Change::EvalFile);
        }
        if is(b"SyzygyPath") {
            self.syzygy_path = path(value)?;
            return Ok(Change::Syzygy);
        }
        if is(b"BookFile") {
            self.book_file = path(value)?;
            return Ok(Change::BookFile);
        }
        if is(b"MultiPV") {
            self.multi_pv = count(value, 1, MAX_LINES)?;
        } else if is(b"Move Overhead") {
            self.move_overhead_ms = number(value, 0, MAX_OVERHEAD_MS)?;
        } else if is(b"SyzygyProbeDepth") {
            self.syzygy_probe_depth = number(value, 1, 100)?;
        } else if is(b"SyzygyProbeLimit") {
            self.syzygy_probe_limit = number(value, 0, 7)?;
        } else if is(b"Ponder") {
            self.ponder = flag(value)?;
        } else if is(b"UCI_Chess960") {
            self.chess960 = flag(value)?;
        } else if is(b"UCI_ShowWDL") {
            self.show_wdl = flag(value)?;
        } else if is(b"UCI_AnalyseMode") {
            self.analyse = flag(value)?;
        } else if is(b"Syzygy50MoveRule") {
            self.syzygy_fifty_moves = flag(value)?;
        } else if is(b"OwnBook") {
            self.own_book = flag(value)?;
        } else {
            return Err(OptionError::Unknown);
        }
        Ok(Change::None)
    }
}

/// Reads a number and pulls it into range, because GUIs do offer users values out of range.
fn number(value: &[u8], min: i64, max: i64) -> Result<i64, OptionError> {
    parse_int(value)
        .map(|n| n.clamp(min, max))
        .ok_or(OptionError::BadValue)
}

fn count(value: &[u8], min: i64, max: i64) -> Result<usize, OptionError> {
    let n = number(value, min, max)?;
    usize::try_from(n).ok().ok_or(OptionError::BadValue)
}

const fn flag(value: &[u8]) -> Result<bool, OptionError> {
    if value.eq_ignore_ascii_case(b"true") {
        Ok(true)
    } else if value.eq_ignore_ascii_case(b"false") {
        Ok(false)
    } else {
        Err(OptionError::BadValue)
    }
}

fn path(value: &[u8]) -> Result<Text<MAX_PATH>, OptionError> {
    let mut text = Text::new();
    if value == b"<empty>" {
        return Ok(text);
    }
    if value.len() > MAX_PATH || !value.is_ascii() {
        return Err(OptionError::BadValue);
    }
    for byte in value {
        text.push(*byte);
    }
    Ok(text)
}
