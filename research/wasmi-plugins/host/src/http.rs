//! What the HTTP client a remote-playlist plugin would call through costs:
//! reqwest 0.13 over rustls with the ring provider, built the way
//! `mediainfo::client::Fetcher` builds it.
//!
//! The baseline already has a tokio runtime and an installed rustls provider,
//! because VuIO always has both; only what reqwest adds on top is measured.

use crate::measure::{kib, Report};

pub struct Options {
    pub urls: Vec<String>,
    /// Trust only the certificates in this PEM bundle instead of the platform
    /// verifier. On Linux the platform verifier reads such a bundle
    /// (`/etc/ssl/certs/ca-certificates.crt` in the Docker image); on macOS it
    /// asks Security.framework, whose memory is not comparable.
    pub roots: Option<std::path::PathBuf>,
    /// Close each connection after its response instead of pooling it. A fetch
    /// once a day gains nothing from keep-alive, and an idle pooled connection
    /// keeps its read buffer — which hyper grows for a fast download.
    pub no_pool: bool,
}

/// Read a response a chunk at a time. With `keep`, the chunks are collected
/// into one body, as `read_capped` does; without, only counted, as a streaming
/// importer would.
async fn get(client: &reqwest::Client, url: &str, keep: bool) -> String {
    let mut response = match client.get(url).send().await {
        Ok(response) => response,
        Err(error) => return format!("failed: {error}"),
    };
    let status = response.status();
    let mut body = Vec::new();
    let mut total = 0;
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                total += chunk.len();
                if keep {
                    body.extend_from_slice(&chunk);
                }
            }
            Ok(None) => break,
            Err(error) => return format!("failed mid-body: {error}"),
        }
    }
    format!(
        "{status}, {} received{}",
        kib(total as isize),
        if keep { ", kept whole" } else { ", streamed" }
    )
}

pub fn run(options: Options) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _ = rustls::crypto::ring::default_provider().install_default();

    runtime.block_on(async {
        let report = Report::start(&format!(
            "reqwest 0.13 + rustls (ring), {}{}",
            options
                .roots
                .as_ref()
                .map_or("platform verifier".to_owned(), |path| format!(
                    "roots from {}",
                    path.display()
                )),
            if options.no_pool {
                ", no connection pool"
            } else {
                ""
            }
        ));

        let mut builder = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(5));
        if options.no_pool {
            builder = builder.pool_max_idle_per_host(0);
        }
        if let Some(path) = &options.roots {
            let pem = std::fs::read(path).expect("read the PEM bundle");
            let certificates =
                reqwest::Certificate::from_pem_bundle(&pem).expect("parse the PEM bundle");
            let count = certificates.len();
            builder = builder.tls_certs_only(certificates);
            report.row("read + parse PEM bundle", &format!("{count} roots"));
        }
        let client = builder.build().expect("build the client");
        report.row("Client::build", "");

        for url in &options.urls {
            let outcome = get(&client, url, false).await;
            report.row(&format!("GET {url} (streamed)"), &outcome);
            let outcome = get(&client, url, true).await;
            report.row(&format!("GET {url} (whole body, then dropped)"), &outcome);
        }

        drop(client);
        // Let the pooled connection's task notice the client is gone.
        tokio::task::yield_now().await;
        report.row("drop Client (pool and TLS sessions)", "");
    });
}
