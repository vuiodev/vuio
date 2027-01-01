#!/bin/bash
cargo fmt -p vuio-core -p vuio-cli -p vuio-cast -- --check
cargo clippy -p vuio-core -p vuio-cli -p vuio-cast --all-targets --all-features -- -D warnings