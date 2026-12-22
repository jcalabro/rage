# Networks

`rage.net` is built into the engine. Set `RAGE_NET` while building, or the UCI option `EvalFile`,
to use another one. Every network comes from our own engine's games against itself; no outside
positions or evaluations are used.

Nets are named after their data. All were trained with `just train NAME FILES --trust 0.8`: each
position's target is 80% what the search thought and 20% how the game ended. `--trust` and the
length of training matter more than anything else we tried; see below.

| Net | Learned from | Positions | Strength at 1+0.01 |
| --- | --- | --- | --- |
| first | 961,011 games of the piece-square evaluation, 88 million usable positions | 800 million, trust 0.4 | +246 ± 53 Elo over that evaluation |
| t80-200 | the same games | 200 million | about +200 over `first`: +164 for less training and more trust, then +23 and +13 for better values of both |
| two | 677,360 games of `first`, 60 million positions | 150 million | +154 ± 31 over t80-200, +332 ± 48 over `first` |
| three | those and 256,000 games of t80 (22 million positions) | 200 million | +24 ± 12 over `two` |
| **four** | those and 382,000 games of `two` (31 million positions) | 260 million | +55 ± 18 over `three` |
| **four-c** | the same recipe once `two` had played 675,000 games (55 million positions) | 350 million | +26 ± 13 over `four`. This is `rage.net` |

## What we learned

- **Do not train for long on few games.** Positions of one game share its result, and the network
  learns games by heart. `first` saw each position nine times; the same recipe with one and a half
  passes was 164 Elo stronger. A wider network memorises better and played worse for it.
- **Trust the search, but not blindly.** 80% search score beat 60% by 23 ± 12 Elo and 90% by
  25 ± 18. In turn 60% beat 40% by 70 ± 27 and 100% by 81 ± 30.
- **Throw old games away.** Adding the piece-square evaluation's games to those of `first` cost
  26 ± 20 Elo.
- `just judge` predicts none of this reliably. It is good for finding overtraining, and games
  decide.
- **Measure on a quiet machine, and only finished nets.** `four-c` was first measured at +33 ± 15
  while another net was still being trained: 52 of 3,210 games were lost on time. The number above
  is from a second match with nothing else running. The lab now refuses to start on a busy machine
  and calls a match with too many faults spoiled.
