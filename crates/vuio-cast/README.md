# vuio-cast

Async Google Cast (Chromecast) client for Rust, built on [tokio](https://tokio.rs).
Discover, connect to, and control Cast devices, with TLS, heartbeats, reconnection
and request-response correlation handled for you.

Used by [VuIO](https://github.com/vuiodev/vuio) for Chromecast and Google TV playback.

## Credit

This is a fork of [oxicast](https://github.com/denniskribl/oxicast) by **Dennis Kribl**,
published under a distinct name so it cannot be confused with, or accidentally
substituted for, the original crate.

## Changes from upstream

- TLS uses rustls's `aws-lc-rs` provider, whose key exchange offers the post-quantum
  hybrid X25519MLKEM768 first. `rustls` and `tokio-rustls` are built with
  `default-features = false` and only that provider, so dependents compile one
  crypto backend.

## License

Dual-licensed under MIT / Apache-2.0, the same as upstream. See
[LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

Original project: https://github.com/denniskribl/oxicast
