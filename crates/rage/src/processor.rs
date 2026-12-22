//! Refuses to run on a processor that lacks instructions this build uses.
//!
//! Without this the program would die of an illegal instruction in the middle of something, and
//! nobody would know why.

use carbyne_sys::cpu::CpuFeatures;

/// Each instruction set that may be switched on for a build, whether it is, and how to tell that
/// the processor has it. Those left out come with one of these on every processor ever made.
const WANTED: [(bool, CpuFeatures); 12] = [
    (cfg!(target_feature = "ssse3"), CpuFeatures::X86_SSSE3),
    (cfg!(target_feature = "sse4.1"), CpuFeatures::X86_SSE4_1),
    (cfg!(target_feature = "sse4.2"), CpuFeatures::X86_SSE4_2),
    (cfg!(target_feature = "popcnt"), CpuFeatures::X86_POPCNT),
    (cfg!(target_feature = "avx"), CpuFeatures::X86_AVX),
    (cfg!(target_feature = "avx2"), CpuFeatures::X86_AVX2),
    (cfg!(target_feature = "bmi1"), CpuFeatures::X86_BMI1),
    (cfg!(target_feature = "bmi2"), CpuFeatures::X86_BMI2),
    (cfg!(target_feature = "avx512f"), CpuFeatures::X86_AVX512F),
    (cfg!(target_feature = "avx512vl"), CpuFeatures::X86_AVX512VL),
    (cfg!(target_feature = "avx512bw"), CpuFeatures::X86_AVX512BW),
    // The later AVX-512 instructions all came together with this one.
    (cfg!(target_feature = "avx512vnni"), CpuFeatures::X86_VAES),
];

/// Whether the processor has everything this build may use.
pub(crate) fn suffices() -> bool {
    let has = CpuFeatures::detected();
    WANTED
        .iter()
        .all(|(used, feature)| !used || has.contains(*feature))
}
