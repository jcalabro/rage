# rage

A UCI chess engine in Rust, written from scratch with no dependencies except
[carbyne](https://github.com/jcalabro/carbyne), a `no_std` replacement for the standard library.

Almost all of it is written by AI, and we build it in the open: [plans/PLAN.html](plans/PLAN.html)
is the plan and its progress, and [PROVENANCE.md](PROVENANCE.md) says where ideas came from.

## Working on it

The only requirement is [Nix](https://nixos.org). Every tool is pinned in `flake.nix`.

```sh
./scripts/env.sh default just         # list the recipes
./scripts/env.sh default just check   # everything that must pass before a commit
./scripts/env.sh default just fast rage-core   # inner loop for one crate
```

Licensed under either of Apache-2.0 or MIT, at your option.
