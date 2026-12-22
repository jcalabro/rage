#!/bin/sh
# Cargo calls this in place of rustc. The code that starts the program is in carbyne-sys, and runs
# before we can check the processor. So that crate is built for the oldest one.
case " $* " in
    *" --crate-name carbyne_sys "*) exec "$@" -C target-cpu=x86-64 ;;
    *) exec "$@" ;;
esac
