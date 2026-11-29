# What a wasmi plugin system would cost VuIO in RAM

Research for [issue #68](https://github.com/vuiodev/vuio/issues/68) (import M3U
playlists from a URL). The idea from the thread: put `reqwest` back into the
default build, give it to plugins as a host function, and let a feature like
#68 live in a [wasmi](https://github.com/wasmi-labs/wasmi) plugin instead of in
`main`. The constraint: VuIO stays near 10 MB RSS. This directory measures
what that would cost and holds the harness, so the numbers can be checked and
re-run.

## Answer

**About 0.1 MB of heap while a plugin is loaded, and 0.3 MB more while it
runs.** That holds if the plugin system follows the five rules below. Ignore
them and the same plugin costs 2.5–7 MB.

| | heap | when |
|---|---:|---|
| wasmi `Engine` | under 1 KiB | always |
| compiled plugin (36 KB `.wasm`, lazy translation) | 56 KiB; 112–118 KiB once its functions have run | while the plugin is loaded |
| instance + one refresh of all 11,589 iptv-org channels (2.6 MB list, streaming ABI) | +267 KiB | during the refresh, if the instance is dropped afterwards |
| `reqwest` client, roots loaded the way Linux loads them | 84–90 KiB | while a client exists |
| one streamed 2.6 MB HTTPS download | ≈ +0.5 MiB peak | during the download |

Measured inside a running VuIO (macOS, empty library): idle footprint **6.0
MiB**. Loading the plugin system and running one streaming refresh of the full
list, then a real HTTPS fetch of it, left the process at **6.8 MiB**: +0.8 MiB.
Most of that is macOS keeping freed blocks rather than live memory. Once the
plugin was unloaded, the heap was 0.4 KiB above where it started.

In the binary, wasmi adds **1.0 MB** (+1,010,992 bytes) to `vuio`, and reqwest
adds **0.6 MB** (+613,840 bytes). On Linux the code pages a run touches count
in RSS. They are clean, shared and reclaimable, but `top` shows them, so expect
most of wasmi's megabyte there once a plugin has run. On Linux the binary
growth is a larger share of what a user sees than the heap is — see
[what was not measured](#what-was-not-measured).

Speed is not a concern at this scale. Compiling the plugin takes 0.2 ms,
instantiating 20 µs, and parsing and delivering 11,589 channels 29 ms in the
interpreter.

### The five rules

Each one is worth megabytes; the tables under [Results](#results) are the
evidence.

1. **Stream the body across the boundary; never copy it whole into linear
   memory.** Wasm memory can only grow. With a whole-body ABI the 2.6 MB list
   cost a 5.4 MiB heap peak and +5.9 MiB of footprint, and left 2.8 MiB of
   linear memory for the life of the instance. Reading it 16 KiB at a time
   peaked at 0.38 MiB, and linear memory stayed at 256 KiB.
2. **Require plugins to link with a small stack**
   (`-C link-arg=-zstack-size=65536`). Rust's wasm32 default puts a 1 MiB stack
   in linear memory. It is free until the first `memory.grow`, when wasmi
   reallocates and copies the whole buffer. A 13 KB playlist then cost +2.5 MiB
   instead of +0.4 MiB. The host can enforce this at load time by refusing
   modules whose initial memory is more than a few pages.
3. **Use lazy translation**, wasmi's default, which still validates up front.
   For the 1.2 MB regex plugin, eager compilation kept 3.8 MiB and lazy
   translation 1.6 MiB. For the small plugin the figures are 143 KiB and 56 KiB.
4. **Instantiate per run and drop afterwards.** An instance keeps its grown
   linear memory forever, while instantiating takes about 20 µs and 140 KiB for
   a small plugin. So a daily refresh should create a `Store`, run, and drop it.
   Keeping the `Module` compiled between runs costs about 115 KiB; dropping it
   too and recompiling from the file (0.2 ms) costs nothing between runs.
5. **Build the HTTP client per run, with no connection pool.** An idle pooled
   connection keeps hyper's read buffer, which grows during a fast download:
   +440–460 KiB after one large GET. With `pool_max_idle_per_host(0)` the heap
   went back to the ~90 KiB of the client itself, and dropping the client
   returned that too.

Also cap every instance's linear memory with `StoreLimits` and meter CPU with
fuel (`Config::consume_fuel`). A 1 MiB cap is enough for the streaming plugin
on the 2.6 MB list, and it makes the whole-body one trap cleanly instead of
growing.

### Does #68 need reqwest in main?

Yes, if it is a plugin. wasmi has no networking of its own (no WASI, no
sockets), so every byte a plugin fetches comes through a host function, and
the host needs an HTTPS client. `http_client.rs` is cleartext-only by design,
and reqwest is already in the tree for `mediainfo`.

As a native feature instead of a plugin, #68 needs that same reqwest plus the
playlist parser VuIO already has. **So the plugin system's own price over a
native implementation is wasmi itself:** about 0.1 MiB of heap while a plugin
is loaded, and 1.0 MB of binary.

## Method

Everything here runs on stable Rust (no nightly) in its own workspace, outside
the VuIO build; CI never compiles it.

- **`plugin/`** is the plugin #68 would be: about 150 lines of plain `std` with
  no dependencies, compiled to `wasm32-unknown-unknown`. It calls the host's
  `http_get`, parses extended M3U, and hands each channel back through
  `playlist_entry` one at a time, so no second copy of the list is built. It
  has two entry points: `refresh` (the whole body copied in) and
  `refresh_streaming` (16 KiB chunks). The `regex` feature adds one ordinary
  crate, a group filter, to show how a plugin's size moves the module cost.
- **`host/`** is `plugin-host`. It embeds wasmi 2.0.4 with `std` and
  `validate` (plugins are untrusted) and without `wat` and `memory64`, runs the
  plugin through every stage of its life, and prints heap, footprint and wall
  time after each.
  - The heap figures come from a counting global allocator and are exact and
    portable.
  - The footprint is macOS `phys_footprint` (Linux: VmRSS).
  - The allocator forwards `alloc_zeroed`, which matters: wasmi allocates
    linear memory zeroed and lazily, and touching it would overstate the
    instance.
- **The wasmi tables are deterministic.** `http_get` serves the playlist from
  memory instead of the network, but still copies the body, as a client would.
- **The HTTP tables use the real network**, with reqwest 0.13.5 and rustls
  0.23.46 (ring), built the way `mediainfo::client::Fetcher` builds it. The
  lockfile started as VuIO's, so these are the versions VuIO ships.
- **Fixtures**: [`countries/il.m3u`](https://iptv-org.github.io/iptv/countries/il.m3u)
  (the issue's example: 13 KB, 49 channels) and
  [`index.m3u`](https://iptv-org.github.io/iptv/index.m3u) (all of iptv-org:
  2.6 MB, 11,589 channels), fetched on 2026-11-29.
- **In-situ**: `plugin-host insitu` links `vuio-core` with its default features,
  which is what the `vuio` binary links. It starts `Runtime` on a scratch config
  bound to 127.0.0.1, lets it settle, and then loads the plugin system and the
  HTTP client into the live process.
- The release profile is identical to the VuIO workspace's (fat LTO,
  `panic = "abort"`, stripped). Measured on an Apple-silicon Mac, macOS,
  rustc 1.100.0.

Each scenario is a fresh process. `./run.sh` rebuilds everything and prints
every standalone table; [`results/macos-arm64.md`](results/macos-arm64.md) is
that output, and every number below comes from it unless marked in-situ.

## Results

"Δ" is relative to the process just before the first stage. Footprint moves in
16 KiB pages and never comes back down on macOS ([why](#reading-the-footprint-column)),
so read the heap columns for what is live.

### The recommended shape, end to end

The 36 KB plugin linked with a 64 KiB stack, the streaming ABI, lazy
translation, and the full 2.6 MB list:

| stage | heap live Δ | time |
|---|---:|---:|
| `Engine::new` | 0.4 KiB | 1 µs |
| `Module::new`, `.wasm` bytes dropped | 56.0 KiB | 0.19 ms |
| instantiate (`Linker` + `Store` + `Instance`; linear memory 128 KiB) | 195.3 KiB | 22 µs |
| refresh: 11,589 channels streamed (linear memory 256 KiB, peak 385.6 KiB) | 385.4 KiB | 29.3 ms |
| instance dropped; module kept, its functions now translated | 117.9 KiB | |
| module and engine dropped | −0.2 KiB | |

### The same plugin, built and called differently

State after the first refresh:

| plugin stack | ABI | playlist | linear memory | heap live Δ | heap peak Δ | footprint Δ |
|---|---|---|---:|---:|---:|---:|
| 1 MiB (Rust default) | whole body | 13 KB | 1,152 KiB | 2,299.7 KiB | 2,300.4 KiB | 2,528 KiB |
| 64 KiB | whole body | 13 KB | 192 KiB | 379.7 KiB | 380.4 KiB | 416 KiB |
| 1 MiB (Rust default) | whole body | 2.6 MB | 3,776 KiB | 4,475.7 KiB | 7,070.3 KiB | 6,736 KiB |
| 64 KiB | whole body | 2.6 MB | 2,816 KiB | 2,939.7 KiB | 5,534.3 KiB | 6,016 KiB |
| 64 KiB | **streaming** | 2.6 MB | **256 KiB** | **385.4 KiB** | **385.6 KiB** | **512 KiB** |

The heap counts each `Vec`'s full capacity. wasmi grows linear memory with
`Vec::try_reserve`, which may double, so "heap live" can exceed "linear memory".

### Compilation mode

Module heap after the `.wasm` bytes are dropped, then after the plugin has run
once (instance dropped), and `Module::new` time:

| plugin | Eager | LazyTranslation (default) | Lazy |
|---|---|---|---|
| plain: 36 KB, 24 KB of code | 143.4 / 145.0 KiB, 0.54 ms | 56.0 / 112.2 KiB, 0.17 ms | 59.4 / 117.6 KiB, 0.05 ms |
| with `regex`: 1.19 MB, 734 KB of code, 349 KB of data | 3,889 / 3,899 KiB, 9.6 ms | 1,687 / 2,846 KiB, 3.0 ms | 1,693 / 2,860 KiB, 0.24 ms |

`Lazy` defers validation as well as translation, so a malformed function is
only reported when it is first called. With untrusted plugins the small saving
is not worth that; `LazyTranslation` is the choice.

### A 1 MiB cap on linear memory

| ABI | outcome |
|---|---|
| whole body | the refresh traps (`unreachable`, Rust's allocation-failure abort inside the plugin) and the call returns an error. The host carries on, and dropping the `Store` frees everything: heap back to 94 KiB above baseline |
| streaming | 11,589 channels; linear memory 256 KiB |

### reqwest

Heap live Δ after each step (peak during it in brackets), fetching from
`iptv-org.github.io`:

| step | platform verifier (macOS) | PEM bundle (the Linux path) | PEM bundle, no pool |
|---|---:|---:|---:|
| roots read and parsed (123 certificates) | — | 453.1 (598.2) | 453.1 (598.1) |
| `Client::build` | 18.7 | 83.8 | 83.4 |
| GET 13 KB, streamed | 72.8 (108.4) | 137.9 (165.5) | 89.6 (163.4) |
| GET 2.6 MB, streamed | 536.8 (600.3) | 579.7 (643.2) | **89.6 (623.2)** |
| GET 2.6 MB, whole body then dropped | 313.0 (3,643) | 506.1 (3,688) | 89.8 (4,495) |
| client dropped | 0.7 | 0.7 | 0.5 |

All in KiB.

- **Roots.** On Linux, `rustls-platform-verifier` reads a PEM bundle; the
  Docker image ships Alpine's `ca-certificates.crt`. The middle column
  reproduces that path with macOS's `/etc/ssl/cert.pem`. On macOS the verifier
  asks Security.framework instead, whose memory the counter cannot see.
- **The pool.** The jump after a large streamed GET in the first two columns is
  the pooled connection keeping its grown read buffer.
- **Whole body.** A whole-body read peaks well above the body's size because
  the `Vec` doubles as it grows.

### Inside a running VuIO

| stage | heap Δ | footprint Δ |
|---|---:|---:|
| VuIO idle, empty library: footprint 6,128 KiB | 0 | 0 |
| + wasmi `Engine` + `Module` | +56.0 KiB | +112 KiB |
| + instance, one streaming refresh of 11,589 channels | +386 KiB | +347 KiB |
| instance dropped (engine and module kept) | +119 KiB | — |
| + reqwest client, one streamed 2.6 MB HTTPS GET, client dropped | +425 KiB, freed when the connection task finished | +827 KiB |
| engine and module dropped | +0.4 KiB | process at 6,955 KiB (6.8 MiB) |

This table comes from one run with a harness bug: the 2.6 MB fixture was read
after the baseline. The numbers above have exactly its size, 2,613.3 KiB,
subtracted; the harness is fixed.

They match the standalone tables. The plugin system costs the same inside VuIO
as alone (56, 386 and 119 KiB here against 56, 385 and 118 there), and the
heap returns to baseline.

### Binary size

The `vuio` binary is `vuio-core` with its default features. Sizes are for
macOS arm64 with the workspace release profile:

| | bytes | Δ |
|---|---:|---:|
| as shipped | 14,560,912 | |
| + wasmi (`std`, `validate`) | 15,571,904 | +1,010,992 (+0.96 MiB) |
| + reqwest (`rustls-no-provider`) | 15,174,752 | +613,840 (+0.59 MiB) |
| + both | 16,202,224 | +1,641,312 (+1.57 MiB) |

wasmi brings seven crates and no system dependencies: `wasmi`, `wasmi_core`,
`wasmi_ir`, `wasmi_collections`, `wasmparser`, `spin` and `libm`. reqwest
brings about 37 on top of what VuIO already links. VuIO already has tokio,
hyper and rustls, so most of the 37 are the `url`/`idna` stack with its ICU
tables, plus `hyper-rustls`, `tower` and the platform verifier.

## Reading the footprint column

macOS keeps freed large blocks resident in its malloc zone. `vmmap` lists them
as "Malloc Large (empty)": 5.4 MB of them after the whole-body run, with the
live heap 0.1 KiB above baseline. `malloc_zone_pressure_relief` did not release
them. So on macOS the footprint after a drop is a high-water mark, not live
memory.

The shipped Linux builds are static musl, whose allocator unmaps large blocks
when they are freed. There the instance-per-run pattern should hand the memory
back between refreshes. That is inferred from the allocator, not measured.

## What was not measured

- **Linux.** Every number is from macOS. The heap columns are the same
  allocations on any platform. RSS on Linux also counts touched code pages. On
  macOS, 1,008 of the harness's 1,248 KiB of code was resident after a run,
  because the kernel maps file pages in clusters. So plan on most of wasmi's
  1 MB of code being resident once a plugin has run.
- **A real database write.** `playlist_entry` only counts. Writing rows costs
  the same whether the parsing happened in a plugin or in native code.
- **The in-situ run more than once.** VuIO cannot keep SSDP off the LAN.
  Loopback is never a usable SSDP interface, so it falls back to the primary
  one, and for the few seconds of a run it multicasts a NOTIFY whose LOCATION
  is `http://127.0.0.1:…`. Re-run `insitu` only where a brief announcement does
  not matter.

## Reproducing

```sh
cd research/wasmi-plugins
./run.sh | tee results/$(uname -s | tr A-Z a-z)-$(uname -m).md
# In-situ (announces briefly over SSDP, see above):
cargo build --release -p plugin-host --features vuio,http
target/release/plugin-host insitu /tmp/vuio-probe \
    target/variants/plain-64k-stack.wasm target/fixtures/index.m3u \
    https://iptv-org.github.io/iptv/index.m3u
```

This needs the `wasm32-unknown-unknown` target, which `rustup target add`
installs on stable.
