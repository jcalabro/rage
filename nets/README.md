# Networks

`rage.net` is built into the engine. Set `RAGE_NET` while building, or the UCI option `EvalFile`,
to use another one. Every network comes from our own engine's games against itself; no outside
positions or evaluations are used.

| Name | Games | Training | Result |
| --- | --- | --- | --- |
| first | 961,011 games, 88 million usable positions, 3000 nodes a move, played with a material and piece-square evaluation (`rage-data generate --seed 1`, commit ac073a5) | 800 million positions, 40% search score and 60% game result, 11 minutes | +246 ± 53 Elo over the piece-square evaluation at 1+0.01 |
