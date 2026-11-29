//! The same costs inside a running VuIO: start `vuio_core::Runtime` on a scratch
//! config, let it settle, then add the plugin system and the HTTP client to the
//! live process and watch its footprint.
//!
//! The server binds 127.0.0.1 with mDNS off and is shut down before this
//! returns. **SSDP cannot be kept off the LAN**: loopback is never a usable SSDP
//! interface, so VuIO falls back to the primary one and multicasts a NOTIFY for
//! the few seconds the run lasts. Its LOCATION is `http://127.0.0.1:…`, which no
//! other machine can fetch, but a TV on the same network does receive it — run
//! this where that does not matter.

use crate::measure::{kib, Report};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub struct Options {
    pub scratch: std::path::PathBuf,
    #[cfg(feature = "wasmi")]
    pub wasm: std::path::PathBuf,
    #[cfg(feature = "wasmi")]
    pub playlist: std::path::PathBuf,
    #[cfg(feature = "http")]
    pub url: String,
}

const PORT: u16 = 18_481;

fn write_config(scratch: &std::path::Path) -> std::path::PathBuf {
    let media = scratch.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let config = scratch.join("config.toml");
    std::fs::write(
        &config,
        format!(
            r#"[server]
port = {PORT}
interface = "127.0.0.1"
ip = "127.0.0.1"
name = "wasmi-probe"
uuid = "5f2b8c1e-0d3a-4c7e-9b61-2a4f8e6d0c13"

[network]
interface_selection = "lo0"
multicast_ttl = 1
announce_interval_seconds = 300
mdns_enabled = false

[media]
scan_on_startup = false
watch_for_changes = false
supported_extensions = ["mp4", "mp3"]

[[media.directories]]
path = "{media}"
recursive = true

[database]
path = "{database}"
vacuum_on_startup = false
backup_enabled = false

[web_ui]
enabled = false
port = {web}

[management]
[mcp]
[mediainfo]
"#,
            media = media.display(),
            database = scratch.join("media.db").display(),
            web = PORT + 1,
        ),
    )
    .unwrap();
    config
}

fn wait_until_listening() {
    let deadline = Instant::now() + Duration::from_secs(20);
    while TcpStream::connect(("127.0.0.1", PORT)).is_err() {
        assert!(Instant::now() < deadline, "VuIO did not start listening");
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run(options: Options) {
    let config = write_config(&options.scratch);
    // What the plugin "downloads", read before any baseline so it is not counted.
    #[cfg(feature = "wasmi")]
    let playlist: &'static [u8] = Vec::leak(std::fs::read(&options.playlist).unwrap());
    // The runtime `vuio-cli` builds. The server runs on its workers; this thread
    // only measures, and drives the runtime with `block_on` when it needs to.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let handle = {
        let _context = runtime.enter();
        vuio_core::Runtime::start(
            vuio_core::RuntimeOptions::new()
                .config_path(&config)
                .log_file(options.scratch.join("vuio.log"))
                .log_level("warn"),
        )
    };
    wait_until_listening();
    // Startup work (schema, cleanup, first announcements) finishes well inside this.
    std::thread::sleep(Duration::from_secs(3));

    let (footprint, peak) = crate::measure::footprint();
    let report = Report::start(&format!(
        "inside a running VuIO (idle, empty library): footprint {} at start, peak {}",
        kib(footprint as isize),
        kib(peak as isize)
    ));
    std::thread::sleep(Duration::from_secs(2));
    report.row("VuIO idle, 2 s later (noise floor)", "");

    #[cfg(feature = "wasmi")]
    let kept = {
        use wasmi::{Config, Engine, Linker, Module, Store};
        let engine = Engine::new(&Config::default());
        let module = Module::new(&engine, std::fs::read(&options.wasm).unwrap()).unwrap();
        report.row("+ wasmi Engine + Module", "");

        // The streaming ABI over the fixture, as in `plugin.rs`, minus the knobs.
        let mut linker = Linker::<usize>::new(&engine);
        linker
            .func_wrap(
                "vuio",
                "http_get",
                move |_: wasmi::Caller<'_, usize>, _: i32, _: i32| playlist.len() as i32,
            )
            .unwrap()
            .func_wrap(
                "vuio",
                "http_read",
                |_: wasmi::Caller<'_, usize>, _: i32, _: i32| {},
            )
            .unwrap()
            .func_wrap(
                "vuio",
                "http_read_at",
                move |mut caller: wasmi::Caller<'_, usize>,
                      dst: i32,
                      offset: i32,
                      len: i32|
                      -> i32 {
                    let start = (offset as usize).min(playlist.len());
                    let end = (start + len as usize).min(playlist.len());
                    let memory = caller
                        .get_export("memory")
                        .and_then(wasmi::Extern::into_memory)
                        .unwrap();
                    memory
                        .write(&mut caller, dst as usize, &playlist[start..end])
                        .unwrap();
                    (end - start) as i32
                },
            )
            .unwrap()
            .func_wrap(
                "vuio",
                "playlist_entry",
                |mut caller: wasmi::Caller<'_, usize>,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32| {
                    *caller.data_mut() += 1;
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, 0usize);
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "alloc")
            .unwrap();
        let refresh = instance
            .get_typed_func::<(i32, i32), i32>(&store, "refresh_streaming")
            .unwrap();
        let url = b"https://iptv-org.github.io/iptv/countries/il.m3u";
        let pointer = alloc.call(&mut store, url.len() as i32).unwrap();
        instance
            .get_memory(&store, "memory")
            .unwrap()
            .write(&mut store, pointer as usize, url)
            .unwrap();
        let count = refresh
            .call(&mut store, (pointer, url.len() as i32))
            .unwrap();
        report.row(
            "+ instance, one streaming refresh",
            &format!("{count} entries from {}", kib(playlist.len() as isize)),
        );
        drop(store);
        report.row("instance dropped (Engine + Module kept)", "");
        (engine, module)
    };

    #[cfg(feature = "http")]
    {
        let outcome = runtime.block_on(async {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .pool_max_idle_per_host(0)
                .build()
                .unwrap();
            let mut response = client.get(&options.url).send().await.unwrap();
            let mut received = 0;
            while let Some(chunk) = response.chunk().await.unwrap() {
                received += chunk.len();
            }
            format!("{} streamed from {}", kib(received as isize), options.url)
        });
        // The connection task runs on a worker and frees its read buffer when it
        // next runs; give it the moment it needs before reading the heap.
        std::thread::sleep(Duration::from_millis(500));
        report.row("+ reqwest client, one HTTPS GET, client dropped", &outcome);
    }

    #[cfg(feature = "wasmi")]
    drop(kept);
    #[cfg(feature = "wasmi")]
    report.row("Engine + Module dropped", "");

    handle.request_shutdown();
    if let Err(error) = runtime.block_on(handle.wait()) {
        eprintln!("VuIO stopped with: {error:#}");
    }
}
