use carbyne_sys::ProcessArgs;
use rage_uci::parse_int;

/// The value after the `nth` occurrence of a flag.
#[must_use]
pub fn flag(args: ProcessArgs, name: &[u8], nth: usize) -> Option<&'static [u8]> {
    let mut left = nth;
    for at in 2..args.argc() {
        if args.arg(at) == Some(name) {
            if left == 0 {
                return args.arg(at + 1);
            }
            left -= 1;
        }
    }
    None
}

/// The number after a flag, or the default if there is no such flag.
pub fn number(args: ProcessArgs, name: &[u8], default: usize) -> Result<usize, &'static str> {
    flag(args, name, 0).map_or(Ok(default), |text| {
        parse_int(text)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("a number is malformed")
    })
}
