//! The statistics against known answers, and the runner against engines that misbehave.
#![no_std]
#![no_main]

use carbyne_sys::ProcessArgs;
use rage_lab::{Bounds, Penta, Verdict, decide, percent_busy, ticks, waited};
use rage_testkit::{Outcome, Test, Tester, run};

carbyne_sys::entry!(main);

fn main(args: ProcessArgs) -> i32 {
    macro_rules! list {
        ($($name:ident),* $(,)?) => {
            &[$(Test { name: stringify!($name), run: $name }),*]
        };
    }
    run(
        args,
        "lab",
        list![published_results, verdicts, mirror_images, busy_machines],
    )
}

fn close(t: &Tester, got: f64, want: f64, within: f64, what: &str) -> Outcome {
    t.ensure(
        (got - want).abs() <= within,
        format_args!("{what}: got {got}, want {want}"),
    )
}

/// Results of finished tests on Stockfish's public test server, with the numbers it shows.
fn published_results(t: &Tester) -> Outcome {
    let long = Penta([50, 39_938, 114_463, 40_964, 38]);
    close(
        t,
        long.log_ratio(0.5, 2.5),
        2.936_576_27,
        1e-4,
        "a long test",
    )?;
    let short = Penta([221, 24_426, 57_029, 24_988, 216]);
    close(t, short.log_ratio(0.0, 2.0), 2.95, 0.01, "a short test")?;
    let huge = Penta([1, 2517, 10_770, 2762, 1]);
    close(t, huge.log_ratio(0.0, 2.0), 2.94, 0.01, "a very long test")?;
    let release = Penta([5, 3935, 16_495, 9519, 46]).estimate();
    close(t, release.nelo, 71.63, 0.02, "nElo of a release")?;
    close(t, release.nelo_margin, 2.78, 0.01, "its margin")?;
    close(t, release.elo, 32.91, 0.01, "Elo of a release")?;
    close(t, release.elo_margin, 1.29, 0.01, "its margin")
}

fn verdicts(t: &Tester) -> Outcome {
    let bounds = Bounds {
        low: 0.0,
        high: 8.0,
        alpha: 0.05,
        beta: 0.05,
    };
    let (low, high) = bounds.limits();
    close(t, low, -2.944_438_98, 1e-6, "lower limit")?;
    close(t, high, 2.944_438_98, 1e-6, "upper limit")?;
    let nothing = Penta::default();
    t.same(
        &decide(&nothing, &bounds),
        &Verdict::Undecided,
        format_args!("nothing yet"),
    )?;
    t.same(
        &decide(&Penta([0, 0, 0, 0, 200]), &bounds),
        &Verdict::Accept,
        format_args!("only wins"),
    )?;
    t.same(
        &decide(&Penta([200, 0, 0, 0, 0]), &bounds),
        &Verdict::Reject,
        format_args!("only losses"),
    )?;
    t.same(
        &decide(&Penta([0, 0, 200, 0, 0]), &bounds),
        &Verdict::Undecided,
        format_args!("only draws say nothing about the noise"),
    )
}

fn mirror_images(t: &Tester) -> Outcome {
    t.cases(300, |rng, _| {
        let mut counts = [0; 5];
        for count in &mut counts {
            *count = rng.range_u32(400);
        }
        let result = Penta(counts);
        counts.reverse();
        let mirrored = Penta(counts);
        let (a, b) = (result.log_ratio(-3.0, 5.0), mirrored.log_ratio(-5.0, 3.0));
        close(t, a, -b, 1e-6 + a.abs() * 1e-6, "the mirror image")?;
        let (a, b) = (result.estimate(), mirrored.estimate());
        close(t, a.nelo, -b.nelo, 1e-6, "mirrored nElo")
    })
}

fn busy_machines(t: &Tester) -> Outcome {
    let stat = b"cpu  100 20 30 800 50 1 2 3 77 0\ncpu0 1 1 1 1 1 1 1 1 1 1\n";
    t.same(
        &ticks(stat),
        &Some((156, 1006)),
        format_args!("a usual line"),
    )?;
    for bad in [&b""[..], b"cpu", b"cpu0 1 2 3 4", b"cpu 1 2 x 4", b"intr 5"] {
        let got = ticks(bad);
        t.ensure(
            got.is_none_or(|(busy, all)| busy == 0 && all == 0),
            format_args!("nonsense was read as {got:?}"),
        )?;
    }
    let pressure =
        b"some avg10=0.00 avg60=0.04 avg300=1.13 total=14477253193\nfull avg10=0.00 total=7\n";
    t.same(
        &waited(pressure),
        &Some(14_477_253_193),
        format_args!("pressure"),
    )?;
    for bad in [
        &b""[..],
        b"some",
        b"some total=",
        b"some total=x",
        b"full total=5",
    ] {
        t.same(&waited(bad), &None, format_args!("nonsense"))?;
    }
    let now = percent_busy();
    t.ensure(
        now.is_some_and(|n| n <= 100),
        format_args!("this machine is {now:?} percent busy"),
    )
}
