//! End-to-end checks on the engine binary.
#![no_std]
#![no_main]

use carbyne_sys::ProcessArgs;
use rage_testkit::{Outcome, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    run(
        args,
        "engine",
        &[Test {
            name: "harness_runs",
            run: harness_runs,
        }],
    )
}

fn harness_runs(t: &Tester) -> Outcome {
    t.same(&(2 + 2), &4, format_args!("arithmetic"))
}
