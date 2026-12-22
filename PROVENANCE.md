# Provenance

rage is a clean-room engine. No GPL, AGPL or unlicensed source code may be opened while
working on it. This file records where each non-obvious idea came from.

- **Closed:** Stockfish, OpenBench, nnue-pytorch, cutechess (GPL-3.0), Viridithas and Reckless
  (AGPL-3.0), and anything without a licence. We run official binaries as opponents, nothing more.
- **Ideas only:** papers, wikis, blogs, release notes. We write our own code from them.
- **Open:** MIT, Apache-2.0, BSD and CC0 work may be read, with attribution here.

Most of the code is written by Claude, a language model trained on public code that very likely
includes GPL engines. We cannot prove a blank slate. We derive code from specifications, papers and
our own measurements, keep this log, and run a similarity scan before each release.

| Date | Technique or data | Source | Licence |
| --- | --- | --- | --- |
| 2026-12-21 | Linker flags, dev shell layout, lint baseline | carbyne, by the same author | MIT or Apache-2.0 |
| 2026-12-21 | Rules of chess, FEN, UCI and SAN; perft counts used as test vectors | FIDE Laws, the published UCI protocol text, published perft tables | facts |
| 2026-12-21 | Sliding attacks by subtraction on masked lines ("hyperbola quintessence") | general knowledge, described on the Chess Programming Wiki; written from the arithmetic | idea |
| 2026-12-21 | Random numbers and keys from the splitmix64 mixing step | Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators* (2014) | idea |
| 2026-12-21 | Sequential test on normalized Elo with five-outcome pairs | Michel Van den Bergh's papers; checked against published fishtest results, not code | idea |
| 2026-12-21 | Alpha-beta, principal variation search, transposition table, null move, late move reductions, futility and razoring, ProbCut, singular extensions, aspiration windows, shared-table threads | general knowledge of the published literature and wiki; every constant is our own guess or measurement | idea |
| 2026-12-21 | Move ordering from quiet, capture and continuation histories; correction of the evaluation from past search results | the same; engine blogs and release notes describe them in words | idea |
| 2026-12-21 | Table entries protected by XOR of key and data | Hyatt and Mann, *A lock-less transposition table implementation* (2002) | idea |
| 2026-12-21 | Test openings `UHO_Lichess_4852_v1` | official-stockfish/books | CC0 |
| 2026-12-21 | Command-line conventions and compliance check of the match runner | fastchess | MIT |
| 2026-12-21 | Network: king-bucketed, mirrored piece-square inputs, two views, squared clipped activation, output by piece count | Yu Nasu's NNUE paper (2018), articles at cosmo.tardis.ac and asteri.sm, and bullet's documentation; no trainer or engine source was read | idea |
| 2026-12-21 | Clip, multiply by the weight in 16 bits, then multiply and add pairs | general knowledge; follows from the ranges of the numbers, which our loader checks | idea |
| 2026-12-21 | Remembering old sums for each king bucket | general knowledge, usually called "Finny tables" | idea |
| 2026-12-21 | Training data, first generation | our own engine with a material and piece-square evaluation, against itself | ours |
| 2026-12-21 | Syzygy file format and probing rules | Fathom, by Ronald de Man, basil and Jon Dart; read for the format, code written anew | MIT |
| 2026-12-21 | Endgame table files, 3 to 5 men and some with 6 | Internet Archive items `Syzygy345`, `Syzygy6WDL` and `Syzygy6DTZ` | public domain mark |
