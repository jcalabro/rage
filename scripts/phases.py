"""Where does the time of a search go? Profiles the bench with microscope and adds up the parts.

usage: phases.py <engine built with symbols>
"""

import json
import pathlib
import subprocess
import sys
import tempfile

# Each part is everything below these functions, inlined or not. No part calls another.
PARTS = {
    "network: keep the first layer up to date": [
        "rage_nnue::neural::Neural>::catch_up"
    ],
    "network: last layer": ["rage_nnue::kernel::activate"],
    "choose the next move: generate and score": [
        "rage_search::picker::Picker>::make_noisy",
        "rage_search::picker::Picker>::make_quiet",
    ],
    "choose the next move: order and test": ["rage_search::picker::Picker>::next"],
    "make a move": ["rage_core::position::Position>::make"],
    "hash table": [
        "rage_search::table::HashTable>::probe",
        "rage_search::table::HashTable>::store",
    ],
    "threats against the side to move": ["rage_core::position::Position>::attacked_by"],
    "learn from results": ["Search<", ">::learn", ">::remember"],
}


def main() -> int:
    """Record, then print one line for each part."""
    with tempfile.TemporaryDirectory() as folder:
        profile = pathlib.Path(folder) / "bench.usprof"
        subprocess.run(
            ["microscope", "record", "-o", profile, "--", sys.argv[1], "bench", "15"],
            check=True,
            capture_output=True,
        )
        text = subprocess.run(
            ["microscope", "report", profile, "--json", "--limit", "5000"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    report = json.loads(text)
    whole = report["metadata"]["weight"]
    totals = {f["name"]: f["total_weight"] for f in report["functions"]}

    def share(wanted: list[str]) -> float:
        """The percentage of time below the functions with these names."""
        if wanted[0] == "Search<":
            hits = [
                n for n in totals if "Search<" in n and n.endswith(tuple(wanted[1:]))
            ]
        else:
            hits = [n for n in totals if any(w in n for w in wanted)]
            # Closures and trait shims of a function are below it already.
            hits = [n for n in hits if "{closure" not in n and " as " not in n]
        return 100 * sum(totals[n] for n in hits) / whole

    shares = {part: share(names) for part, names in PARTS.items()}
    shares["choose the next move: order and test"] -= shares[
        "choose the next move: generate and score"
    ]
    shares["everything else in the search"] = 100 - sum(shares.values())
    for part, percent in sorted(shares.items(), key=lambda p: -p[1]):
        print(f"{percent:5.1f} %  {part}")
    counters = report["hardware_counters"]
    print(f"{counters['ipc']:.2f} instructions a cycle", end=", ")
    print(f"{counters['branch_miss_rate_pct']:.1f} % of branches guessed wrong")
    return 0


if __name__ == "__main__":
    sys.exit(main())
