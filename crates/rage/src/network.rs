//! The network that is part of the program.

use rage_nnue::{NETWORK_BYTES, Network};

/// Vector instructions prefer data that starts on a cache line.
#[repr(align(64))]
struct Aligned([u8; NETWORK_BYTES]);

static BUILT_IN: Aligned = Aligned(*include_bytes!(env!("RAGE_NET")));

/// The built-in network. There is always one, unless the build used a file that is not a network,
/// which the tests would notice.
pub(crate) fn built_in() -> Option<Network<'static>> {
    Network::trusted(&BUILT_IN.0)
}
