# rage

A UCI chess engine in Rust, written from scratch with no dependencies except
[carbyne](https://github.com/jcalabro/carbyne), a `no_std` replacement for the standard library.

Almost all of it is written by AI, and we build it in the open: [plans/PLAN.html](plans/PLAN.html)
is the plan and its progress, and [PROVENANCE.md](PROVENANCE.md) says where ideas came from.

It plays with a neural network trained only on its own games, reads Syzygy endgame tables and its
own opening books, uses all your cores, and knows Chess960. A supervising process restarts it if it
ever crashes, so a crash does not lose a game.

## Playing

```sh
./scripts/env.sh release just release   # programs for three levels of processor in data/release
```

Add the newest one your processor runs to any chess GUI that speaks UCI; the others say so and
stop. Useful options: `Hash`, `Threads`, `SyzygyPath`, `BookFile` with `OwnBook`, and `EvalFile` for
another network.

## Working on it

The only requirement is [Nix](https://nixos.org). Every tool is pinned in `flake.nix`.

```sh
./scripts/env.sh default just         # list the recipes
./scripts/env.sh default just check   # everything that must pass before a commit
./scripts/env.sh default just fast rage-core   # inner loop for one crate
```

Is a change an improvement? Two snapshots play fast games until the answer is clear, usually within
minutes:

```sh
./scripts/env.sh default just fetch             # opening books and opponents, pinned by hash
./scripts/env.sh default just snapshot old "" main
./scripts/env.sh default just snapshot new
./scripts/env.sh default just try new old
```

Every result, good or bad, goes to [lab/results.jsonl](lab/results.jsonl).

A new network is three commands, and needs a graphics card for the second one:

```sh
./scripts/env.sh default just games third 100000000 --net nets/rage.net
./scripts/env.sh default just train third data/games/third-*.games --positions 200
RAGE_NET=$PWD/data/nets/third.net ./scripts/env.sh default just snapshot third
```

[nets/README.md](nets/README.md) says what each network learned from and which recipes worked. For
more games than one computer can play, `scripts/farm.sh` plays them on several at the lowest
priority.

Licensed under either of Apache-2.0 or MIT, at your option.
