# Results: Darwin arm64, rustc 1.100.0 (0ef1bc386 2026-11-09)

## Binary sizes

- host-bare: 335920 bytes
- host-wasmi: 1365392 bytes
- host-http: 2045408 bytes
- plain-1mib-stack.wasm: 35942 bytes
- plain-64k-stack.wasm: 35939 bytes
- regex-64k-stack.wasm: 1192654 bytes

idle: footprint 1104.4 KiB (peak 1120.4 KiB), heap 0.7 KiB

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-1mib-stack.wasm` (35 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 17 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 216 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 144.0 KiB | 144.0 KiB | 468 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 144.0 KiB | 144.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 1155.3 KiB | 1158.3 KiB | 208.0 KiB | 208.0 KiB | 88 µs | linear memory 1088.0 KiB |
| refresh #1 | 2299.7 KiB | 2300.4 KiB | 2528.0 KiB | 2528.0 KiB | 902 µs | 49 entries; 49 entries / 4.5 KiB delivered so far; linear memory 1152.0 KiB |
| refresh #2 | 2299.7 KiB | 2312.3 KiB | 2528.0 KiB | 2528.0 KiB | 179 µs | 49 entries; 98 entries / 9.0 KiB delivered so far; linear memory 1152.0 KiB |
| drop Store + Instance (Module kept) | 112.2 KiB | 2299.7 KiB | 2528.0 KiB | 2528.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 112.2 KiB | 2312.3 KiB | 2544.0 KiB | 2544.0 KiB | 230 µs | 49 entries |
| drop Module + Engine | -0.2 KiB | 112.2 KiB | 2544.0 KiB | 2544.0 KiB | 8 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-1mib-stack.wasm` (35 KiB), 2613 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 2 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 41 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 160.0 KiB | 160.0 KiB | 233 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 160.0 KiB | 160.0 KiB | 1 µs |  |
| instantiate (Linker + Store + Instance) | 1155.3 KiB | 1158.3 KiB | 224.0 KiB | 224.0 KiB | 31 µs | linear memory 1088.0 KiB |
| refresh #1 | 4475.7 KiB | 7070.3 KiB | 6736.0 KiB | 6736.0 KiB | 33.2 ms | 11589 entries; 11589 entries / 1059.8 KiB delivered so far; linear memory 3776.0 KiB |
| refresh #2 | 4475.7 KiB | 7088.9 KiB | 6736.0 KiB | 6736.0 KiB | 29.3 ms | 11589 entries; 23178 entries / 2119.6 KiB delivered so far; linear memory 3776.0 KiB |
| drop Store + Instance (Module kept) | 112.2 KiB | 4475.7 KiB | 6736.0 KiB | 6736.0 KiB | 8 µs |  |
| instantiate, refresh, drop (instance per run) | 112.2 KiB | 7088.9 KiB | 7904.0 KiB | 7904.0 KiB | 29.3 ms | 11589 entries |
| drop Module + Engine | -0.2 KiB | 112.2 KiB | 7904.0 KiB | 7904.0 KiB | 8 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 973 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 144.0 KiB | 144.0 KiB | 212 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 144.0 KiB | 144.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 208.0 KiB | 208.0 KiB | 21 µs | linear memory 128.0 KiB |
| refresh #1 | 379.7 KiB | 380.4 KiB | 416.0 KiB | 416.0 KiB | 392 µs | 49 entries; 49 entries / 4.5 KiB delivered so far; linear memory 192.0 KiB |
| refresh #2 | 379.7 KiB | 392.3 KiB | 416.0 KiB | 416.0 KiB | 136 µs | 49 entries; 98 entries / 9.0 KiB delivered so far; linear memory 192.0 KiB |
| drop Store + Instance (Module kept) | 112.2 KiB | 379.7 KiB | 416.0 KiB | 416.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 112.2 KiB | 392.3 KiB | 432.0 KiB | 432.0 KiB | 144 µs | 49 entries |
| drop Module + Engine | -0.2 KiB | 112.2 KiB | 432.0 KiB | 432.0 KiB | 6 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 2613 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 29 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 176.0 KiB | 176.0 KiB | 185 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 176.0 KiB | 176.0 KiB | 1 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 224.0 KiB | 224.0 KiB | 23 µs | linear memory 128.0 KiB |
| refresh #1 | 2939.7 KiB | 5534.3 KiB | 6016.0 KiB | 6016.0 KiB | 29.7 ms | 11589 entries; 11589 entries / 1059.8 KiB delivered so far; linear memory 2816.0 KiB |
| refresh #2 | 2939.7 KiB | 5552.9 KiB | 6016.0 KiB | 6016.0 KiB | 29.1 ms | 11589 entries; 23178 entries / 2119.6 KiB delivered so far; linear memory 2816.0 KiB |
| drop Store + Instance (Module kept) | 112.2 KiB | 2939.7 KiB | 6016.0 KiB | 6016.0 KiB | 3 µs |  |
| instantiate, refresh, drop (instance per run) | 112.2 KiB | 5552.9 KiB | 6032.0 KiB | 6032.0 KiB | 29.5 ms | 11589 entries |
| drop Module + Engine | -0.2 KiB | 112.2 KiB | 6032.0 KiB | 6032.0 KiB | 9 µs |  |

## wasmi 2.0.4, LazyTranslation, streaming ABI, `plain-64k-stack.wasm` (35 KiB), 2613 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 26 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 176.0 KiB | 176.0 KiB | 191 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 176.0 KiB | 176.0 KiB | 1 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 224.0 KiB | 224.0 KiB | 22 µs | linear memory 128.0 KiB |
| refresh #1 | 385.4 KiB | 385.6 KiB | 512.0 KiB | 512.0 KiB | 29.3 ms | 11589 entries; 11589 entries / 1059.8 KiB delivered so far; linear memory 256.0 KiB |
| refresh #2 | 385.4 KiB | 385.4 KiB | 512.0 KiB | 512.0 KiB | 29.2 ms | 11589 entries; 23178 entries / 2119.6 KiB delivered so far; linear memory 256.0 KiB |
| drop Store + Instance (Module kept) | 117.9 KiB | 385.4 KiB | 512.0 KiB | 512.0 KiB | 9 µs |  |
| instantiate, refresh, drop (instance per run) | 117.9 KiB | 385.2 KiB | 528.0 KiB | 528.0 KiB | 29.1 ms | 11589 entries |
| drop Module + Engine | -0.2 KiB | 117.9 KiB | 528.0 KiB | 528.0 KiB | 8 µs |  |

## wasmi 2.0.4, Eager, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.5 KiB | 0.5 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.6 KiB | 35.6 KiB | 64.0 KiB | 64.0 KiB | 25 µs |  |
| Module::new | 178.5 KiB | 184.7 KiB | 288.0 KiB | 288.0 KiB | 538 µs |  |
| drop the .wasm bytes | 143.4 KiB | 178.5 KiB | 288.0 KiB | 288.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 282.7 KiB | 285.7 KiB | 336.0 KiB | 336.0 KiB | 22 µs | linear memory 128.0 KiB |
| refresh #1 | 412.4 KiB | 425.0 KiB | 432.0 KiB | 432.0 KiB | 160 µs | 49 entries; 49 entries / 4.5 KiB delivered so far; linear memory 192.0 KiB |
| drop Store + Instance (Module kept) | 145.0 KiB | 412.4 KiB | 432.0 KiB | 432.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 145.0 KiB | 425.0 KiB | 448.0 KiB | 448.0 KiB | 145 µs | 49 entries |
| drop Module + Engine | -0.1 KiB | 145.0 KiB | 448.0 KiB | 448.0 KiB | 7 µs |  |

## wasmi 2.0.4, Eager, whole-body ABI, `regex-64k-stack.wasm` (1164 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.5 KiB | 0.5 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 1165.2 KiB | 1165.2 KiB | 1184.0 KiB | 1184.0 KiB | 1.2 ms |  |
| Module::new | 5054.0 KiB | 5069.6 KiB | 5328.0 KiB | 5328.0 KiB | 9.6 ms |  |
| drop the .wasm bytes | 3889.3 KiB | 5054.0 KiB | 5328.0 KiB | 5328.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 4399.4 KiB | 4423.5 KiB | 5440.0 KiB | 5440.0 KiB | 36 µs | linear memory 448.0 KiB |
| refresh #1 | 4857.1 KiB | 4861.7 KiB | 5488.0 KiB | 5488.0 KiB | 3.0 ms | 18 entries; 18 entries / 1.7 KiB delivered so far; linear memory 832.0 KiB |
| drop Store + Instance (Module kept) | 3898.9 KiB | 4857.1 KiB | 5488.0 KiB | 5488.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 3898.9 KiB | 4869.7 KiB | 5488.0 KiB | 5488.0 KiB | 3.0 ms | 18 entries |
| drop Module + Engine | -0.1 KiB | 3898.9 KiB | 5488.0 KiB | 5488.0 KiB | 34 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 25 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 144.0 KiB | 144.0 KiB | 171 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 144.0 KiB | 144.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 192.0 KiB | 192.0 KiB | 19 µs | linear memory 128.0 KiB |
| refresh #1 | 379.7 KiB | 380.4 KiB | 416.0 KiB | 416.0 KiB | 369 µs | 49 entries; 49 entries / 4.5 KiB delivered so far; linear memory 192.0 KiB |
| drop Store + Instance (Module kept) | 112.2 KiB | 379.7 KiB | 416.0 KiB | 416.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 112.2 KiB | 392.3 KiB | 432.0 KiB | 432.0 KiB | 149 µs | 49 entries |
| drop Module + Engine | -0.2 KiB | 112.2 KiB | 432.0 KiB | 432.0 KiB | 6 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `regex-64k-stack.wasm` (1164 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 1165.1 KiB | 1165.1 KiB | 1184.0 KiB | 1184.0 KiB | 160 µs |  |
| Module::new | 2851.3 KiB | 2866.9 KiB | 2848.0 KiB | 2848.0 KiB | 3.0 ms |  |
| drop the .wasm bytes | 1686.6 KiB | 2851.3 KiB | 2848.0 KiB | 2848.0 KiB | 1 µs |  |
| instantiate (Linker + Store + Instance) | 2196.6 KiB | 2220.7 KiB | 2976.0 KiB | 2976.0 KiB | 44 µs | linear memory 448.0 KiB |
| refresh #1 | 3803.8 KiB | 3804.1 KiB | 4320.0 KiB | 4320.0 KiB | 7.0 ms | 18 entries; 18 entries / 1.7 KiB delivered so far; linear memory 832.0 KiB |
| drop Store + Instance (Module kept) | 2845.6 KiB | 3803.8 KiB | 4320.0 KiB | 4320.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 2845.7 KiB | 3816.5 KiB | 4368.0 KiB | 4368.0 KiB | 3.0 ms | 18 entries |
| drop Module + Engine | -0.2 KiB | 2845.7 KiB | 4368.0 KiB | 4368.0 KiB | 37 µs |  |

## wasmi 2.0.4, Lazy, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.5 KiB | 0.5 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.6 KiB | 35.6 KiB | 64.0 KiB | 64.0 KiB | 25 µs |  |
| Module::new | 94.5 KiB | 95.4 KiB | 160.0 KiB | 160.0 KiB | 47 µs |  |
| drop the .wasm bytes | 59.4 KiB | 94.5 KiB | 160.0 KiB | 160.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 198.7 KiB | 201.7 KiB | 224.0 KiB | 224.0 KiB | 18 µs | linear memory 128.0 KiB |
| refresh #1 | 385.0 KiB | 385.8 KiB | 416.0 KiB | 416.0 KiB | 385 µs | 49 entries; 49 entries / 4.5 KiB delivered so far; linear memory 192.0 KiB |
| drop Store + Instance (Module kept) | 117.6 KiB | 385.0 KiB | 416.0 KiB | 416.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 117.6 KiB | 397.7 KiB | 416.0 KiB | 416.0 KiB | 145 µs | 49 entries |
| drop Module + Engine | -0.1 KiB | 117.6 KiB | 416.0 KiB | 416.0 KiB | 10 µs |  |

## wasmi 2.0.4, Lazy, whole-body ABI, `regex-64k-stack.wasm` (1164 KiB), 12 KiB playlist

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.5 KiB | 0.5 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 1165.2 KiB | 1165.2 KiB | 1184.0 KiB | 1184.0 KiB | 136 µs |  |
| Module::new | 2858.0 KiB | 2859.2 KiB | 2816.0 KiB | 2816.0 KiB | 242 µs |  |
| drop the .wasm bytes | 1693.2 KiB | 2858.0 KiB | 2816.0 KiB | 2816.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 2203.3 KiB | 2227.4 KiB | 2944.0 KiB | 2944.0 KiB | 39 µs | linear memory 448.0 KiB |
| refresh #1 | 3818.1 KiB | 3818.4 KiB | 4400.0 KiB | 4400.0 KiB | 7.4 ms | 18 entries; 18 entries / 1.7 KiB delivered so far; linear memory 832.0 KiB |
| drop Store + Instance (Module kept) | 2859.9 KiB | 3818.1 KiB | 4400.0 KiB | 4400.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 2860.0 KiB | 3830.8 KiB | 4400.0 KiB | 4400.0 KiB | 3.0 ms | 18 entries |
| drop Module + Engine | -0.1 KiB | 2860.0 KiB | 4400.0 KiB | 4400.0 KiB | 45 µs |  |

## wasmi 2.0.4, LazyTranslation, whole-body ABI, `plain-64k-stack.wasm` (35 KiB), 2613 KiB playlist, memory cap 1024 KiB

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 29 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 160.0 KiB | 160.0 KiB | 187 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 160.0 KiB | 160.0 KiB | 1 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 224.0 KiB | 224.0 KiB | 26 µs | linear memory 128.0 KiB |
| refresh #1 | 2974.9 KiB | 2975.0 KiB | 2976.0 KiB | 2976.0 KiB | 398 µs | failed: wasm `unreachable` instruction executed; 0 entries / 0.0 KiB delivered so far; linear memory 192.0 KiB |
| drop Store + Instance (Module kept) | 94.1 KiB | 2974.9 KiB | 2976.0 KiB | 2976.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 94.2 KiB | 2974.8 KiB | 2992.0 KiB | 2992.0 KiB | 54 µs | failed: wasm `unreachable` instruction executed |
| drop Module + Engine | -0.1 KiB | 94.2 KiB | 2992.0 KiB | 2992.0 KiB | 9 µs |  |

## wasmi 2.0.4, LazyTranslation, streaming ABI, `plain-64k-stack.wasm` (35 KiB), 2613 KiB playlist, memory cap 1024 KiB

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Engine::new | 0.4 KiB | 0.4 KiB | 0.0 KiB | 0.0 KiB | 1 µs |  |
| read the .wasm file | 35.5 KiB | 35.5 KiB | 64.0 KiB | 64.0 KiB | 25 µs |  |
| Module::new | 91.1 KiB | 97.2 KiB | 160.0 KiB | 160.0 KiB | 176 µs |  |
| drop the .wasm bytes | 56.0 KiB | 91.1 KiB | 160.0 KiB | 160.0 KiB | 0 µs |  |
| instantiate (Linker + Store + Instance) | 195.3 KiB | 198.3 KiB | 224.0 KiB | 224.0 KiB | 21 µs | linear memory 128.0 KiB |
| refresh #1 | 385.4 KiB | 385.6 KiB | 496.0 KiB | 496.0 KiB | 29.2 ms | 11589 entries; 11589 entries / 1059.8 KiB delivered so far; linear memory 256.0 KiB |
| drop Store + Instance (Module kept) | 117.9 KiB | 385.4 KiB | 496.0 KiB | 496.0 KiB | 2 µs |  |
| instantiate, refresh, drop (instance per run) | 117.9 KiB | 385.2 KiB | 512.0 KiB | 512.0 KiB | 29.1 ms | 11589 entries |
| drop Module + Engine | -0.2 KiB | 117.9 KiB | 512.0 KiB | 512.0 KiB | 7 µs |  |

## reqwest 0.13 + rustls (ring), platform verifier

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| Client::build | 18.7 KiB | 18.7 KiB | 16.0 KiB | 16.0 KiB | 235 µs |  |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (streamed) | 72.8 KiB | 108.4 KiB | 992.0 KiB | 992.0 KiB | 41.8 ms | 200 OK, 12.8 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (whole body, then dropped) | 72.8 KiB | 105.1 KiB | 1040.0 KiB | 1040.0 KiB | 9.3 ms | 200 OK, 12.8 KiB received, kept whole |
| GET https://iptv-org.github.io/iptv/index.m3u (streamed) | 536.8 KiB | 600.3 KiB | 1616.0 KiB | 1616.0 KiB | 87.5 ms | 200 OK, 2613.3 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/index.m3u (whole body, then dropped) | 313.0 KiB | 3643.0 KiB | 6432.0 KiB | 6432.0 KiB | 49.1 ms | 200 OK, 2613.3 KiB received, kept whole |
| drop Client (pool and TLS sessions) | 0.7 KiB | 313.0 KiB | 6432.0 KiB | 6432.0 KiB | 145 µs |  |

## reqwest 0.13 + rustls (ring), roots from /etc/ssl/cert.pem

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| read + parse PEM bundle | 453.1 KiB | 598.2 KiB | 800.0 KiB | 800.0 KiB | 1.4 ms | 123 roots |
| Client::build | 83.8 KiB | 453.1 KiB | 976.0 KiB | 976.0 KiB | 162 µs |  |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (streamed) | 137.9 KiB | 165.5 KiB | 1568.0 KiB | 1568.0 KiB | 46.3 ms | 200 OK, 12.8 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (whole body, then dropped) | 137.9 KiB | 170.2 KiB | 1616.0 KiB | 1616.0 KiB | 16.6 ms | 200 OK, 12.8 KiB received, kept whole |
| GET https://iptv-org.github.io/iptv/index.m3u (streamed) | 579.7 KiB | 643.2 KiB | 2208.0 KiB | 2208.0 KiB | 80.9 ms | 200 OK, 2613.3 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/index.m3u (whole body, then dropped) | 506.1 KiB | 3688.4 KiB | 6320.0 KiB | 6320.0 KiB | 43.5 ms | 200 OK, 2613.3 KiB received, kept whole |
| drop Client (pool and TLS sessions) | 0.7 KiB | 506.1 KiB | 6320.0 KiB | 6320.0 KiB | 112 µs |  |

## reqwest 0.13 + rustls (ring), roots from /etc/ssl/cert.pem, no connection pool

| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |
|---|---:|---:|---:|---:|---:|---|
| read + parse PEM bundle | 453.1 KiB | 598.1 KiB | 800.0 KiB | 800.0 KiB | 1.1 ms | 123 roots |
| Client::build | 83.4 KiB | 453.1 KiB | 944.0 KiB | 944.0 KiB | 123 µs |  |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (streamed) | 89.6 KiB | 163.4 KiB | 1552.0 KiB | 1552.0 KiB | 55.3 ms | 200 OK, 12.8 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/countries/il.m3u (whole body, then dropped) | 89.8 KiB | 170.6 KiB | 1728.0 KiB | 1728.0 KiB | 36.5 ms | 200 OK, 12.8 KiB received, kept whole |
| GET https://iptv-org.github.io/iptv/index.m3u (streamed) | 89.6 KiB | 623.2 KiB | 2016.0 KiB | 2016.0 KiB | 138.2 ms | 200 OK, 2613.3 KiB received, streamed |
| GET https://iptv-org.github.io/iptv/index.m3u (whole body, then dropped) | 89.8 KiB | 4495.3 KiB | 6912.0 KiB | 6912.0 KiB | 97.7 ms | 200 OK, 2613.3 KiB received, kept whole |
| drop Client (pool and TLS sessions) | 0.5 KiB | 89.8 KiB | 6912.0 KiB | 6912.0 KiB | 93 µs |  |
