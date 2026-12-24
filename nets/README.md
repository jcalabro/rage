# Networks

`rage.net` is built into the engine. Set `RAGE_NET` while building, or the UCI option `EvalFile`,
to use another one. Every network comes from our own engine's games against itself; no outside
positions or evaluations are used.

Nets are named after their data. They were trained with `just train NAME FILES --trust 0.8`, or 0.9
where the table says so: each position's target is 80% what the search thought and 20% how the game
ended. `--trust` and the length of training matter more than anything else we tried; see below.

| Net | Learned from | Positions | Strength at 1+0.01 |
| --- | --- | --- | --- |
| first | 961,011 games of the piece-square evaluation, 88 million usable positions | 800 million, trust 0.4 | +246 ± 53 Elo over that evaluation |
| t80-200 | the same games | 200 million | about +200 over `first`: +164 for less training and more trust, then +23 and +13 for better values of both |
| two | 677,360 games of `first`, 60 million positions | 150 million | +154 ± 31 over t80-200, +332 ± 48 over `first` |
| three | those and 256,000 games of t80 (22 million positions) | 200 million | +24 ± 12 over `two` |
| **four** | those and 382,000 games of `two` (31 million positions) | 260 million | +55 ± 18 over `three` |
| **four-c** | the same recipe once `two` had played 675,000 games (55 million positions) | 350 million | +26 ± 13 over `four` |
| r1-all | those, more games of `four` and the first of `four-c`: 233 million positions | 580 million | +57 ± 18 over `four-c` |
| r2-512 | those and games of `r1-all`: 430 million positions | 1,077 million | +38 ± 16 over `r1-all` |
| r2-t90-longer | the same games | 4,308 million, trust 0.9 | +39 ± 7 over `r2-512` at 10,000 nodes a move |
| **r3-512** | those and games of `r2-512`: 1,088 million positions | 4,308 million, trust 0.9 | +19 ± 7 over `r2-t90-longer` at 10,000 nodes a move, **+111 ± 14 over `four-c` at 10+0.1** |
| **r3-long** | the same games | 8,616 million, trust 0.9 | +14 ± 9 over `r3-512`; +10 ± 7 at 10,000 nodes a move |
| **r4-long** | those and games of `r2-t90-longer`, `r3-512` and `r3-long`: 2,204 million positions | 8,616 million, trust 0.9 | +10 ± 7 over `r3-long`; +8 ± 7 at 10,000 nodes a move; **+124 ± 14 over `four-c` at 10+0.1** |
| **r4-longer** | the same games | 17,232 million, trust 0.9 | +9 ± 5 over `r4-long`; +8 ± 7 at 10,000 nodes a move |
| **r5-768** | those and games of `r4-long`: 3,046 million positions, 768 neurons instead of 512 | 17,232 million, trust 0.9 | +7 ± 5 over `r4-longer`; +27 ± 7 at 10,000 nodes a move; +14 ± 11 at 10+0.1. This is `rage.net` |

## Against Stockfish 19

One thread each, 800 games at 1+0.01 and 400 at 10+0.1. "Lopsided" is our usual book, in which one
side starts with an advantage. The balanced openings are 1,000 positions after 8 random moves that
our search calls equal, from
`rage-data openings --low 0 --high 20 --plies 8 --nodes 100000 --seed 99 --count 1000`.

| Net | Time | Openings | Elo |
| --- | --- | --- | --- |
| four-c | 1+0.01 | lopsided | −348 ± 23 |
| r3-512 | 1+0.01 | lopsided | −270 ± 18 |
| r3-long | 10+0.1 | lopsided | −235 ± 15 |
| r3-long | 10+0.1 | balanced | −377 ± 36 |
| r4-long | 10+0.1 | lopsided | −230 ± 15 |
| r4-long | 10+0.1 | balanced | −352 ± 32 |
| r5-768, faster code | 10+0.1 | lopsided | −230 ± 15 |
| r5-768, faster code | 10+0.1 | balanced | −310 ± 31 |

We are much further behind from balanced openings. At 10+0.1 we have won one pair of games out of
200 from those, and none from the lopsided ones.

The last two rows also have code that searches 29 % more positions a second, worth 47 ± 7 Elo
against ourselves at 1+0.01. Against Stockfish the lopsided openings show nothing of it: 160 of 200
pairs ended even, most likely because each engine won the game it began with the advantage. The
balanced ones suggest progress, 42 ± 45, but 400 games are too few to be sure.

## What we learned

- **Do not train for long on few games.** Positions of one game share its result, and the network
  learns games by heart. `first` saw each position nine times; the same recipe with one and a half
  passes was 164 Elo stronger. A wider network memorises better and played worse for it.
- **Trust the search, but not blindly.** With 88 million positions, 80% search score beat 60% by
  23 ± 12 Elo and 90% by 25 ± 18. In turn 60% beat 40% by 70 ± 27 and 100% by 81 ± 30.
- **Throw the oldest games away.** Adding the piece-square evaluation's games to those of `first`
  cost 26 ± 20 Elo. Games of our own older networks still helped, though: with them `r1-all` learned
  from 233 million positions instead of 151 million and was 26 ± 13 Elo stronger.
- **With more games, train longer and trust the search more.** The rules above come from small sets.
  On 430 million positions, 6,000 games each against `r2-512` (2.5 passes, trust 0.8) at 10,000
  nodes a move gave, all ± 7 Elo:

  | Change | Elo |
  | --- | --- |
  | another seed | −2 |
  | 1.25 passes | −24 |
  | 5 passes | +15 |
  | trust 0.7 | −13 |
  | trust 0.9 | +14 |
  | 5 passes, trust 0.9 | +21 |
  | 5 passes, trust 1.0 | +27 |
  | 10 passes, trust 0.9 | +39 |
  | 768 neurons | +17 |
  | 768 neurons, 5 passes, trust 0.9 | +44 |

  Trust 1.0 did not keep its small lead: on 1,088 million positions it was 7 ± 7 Elo worse than 0.9.
- **More games help by themselves.** The same recipe and the same 4,308 million positions of training
  gave 19 ± 7 Elo more with 1,088 million different positions than with 430 million. Doubling them
  again, with 8,616 million positions of training for both, gave another 8 ± 7.
- **A wider network plays better but slower.** With 5 passes and trust 0.9, 768 neurons beat 512 by
  about 23 Elo at equal nodes. On the clock, at 1+0.01, nothing was left of it: −1 ± 6. With more
  games and longer training it begins to pay: with the data and training of `r4-long`, 768 neurons
  won 31 ± 7 at equal nodes and 10 ± 5 on the clock. That is as strong as `r4-longer` (+1 ± 5),
  which trained twice as long. Given both the longer training and 3,046 million positions, 768
  neurons won 27 ± 7 at equal nodes against `r4-longer`, and 9 ± 5 on the clock. With the faster
  code, where they cost about 10 % of the speed, it was 7 ± 5. Part of that is from the additional
  games, so the width alone is worth less.
- `just judge` predicts none of this reliably. It is good for finding overtraining, and games
  decide.
- **Measure on a quiet machine, and only finished nets.** `four-c` was first measured at +33 ± 15
  while another net was still being trained: 52 of 3,210 games were lost on time. The number above
  is from a second match with nothing else running. The lab now refuses to start on a busy machine
  and calls a match with too many faults spoiled.
