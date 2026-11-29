//! The plugin system's cost, stage by stage: engine, compiled module, instance,
//! refreshes, and teardown.

use crate::measure::{kib, Report};
use wasmi::{
    Caller, CompilationMode, Config, Engine, Extern, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

pub struct Options {
    pub wasm: std::path::PathBuf,
    /// What `http_get` "downloads". Read before the baseline: it stands in for
    /// the network, and only the copies the host makes of it are counted.
    pub playlist: Vec<u8>,
    pub mode: CompilationMode,
    pub refreshes: usize,
    pub memory_cap: Option<usize>,
    /// Call `refresh_streaming` instead of `refresh`.
    pub streaming: bool,
    /// Finish with the process's `vmmap --summary` (macOS).
    pub vmmap: bool,
}

/// Per-instance host state: what the host functions need.
struct Host {
    playlist: &'static [u8],
    /// The body of the last fetch as a whole-body HTTP client returns it, held on
    /// the host until the plugin copies it in. Streaming fetches leave it empty
    /// and serve chunks straight from the "network".
    body: Option<Vec<u8>>,
    streaming: bool,
    entries: usize,
    entry_bytes: usize,
    limits: StoreLimits,
}

fn memory(caller: &Caller<'_, Host>) -> wasmi::Memory {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .expect("plugin exports its memory")
}

fn linker(engine: &Engine) -> Linker<Host> {
    let mut linker = Linker::<Host>::new(engine);
    linker
        .func_wrap(
            "vuio",
            "http_get",
            |mut caller: Caller<'_, Host>, url: i32, url_len: i32| -> i32 {
                let memory = memory(&caller);
                let start = url as usize;
                let Some(url) = memory.data(&caller).get(start..start + url_len as usize) else {
                    return -1;
                };
                if !url.starts_with(b"https://") {
                    return -1;
                }
                let host = caller.data_mut();
                let length = host.playlist.len() as i32;
                if !host.streaming {
                    host.body = Some(host.playlist.to_vec());
                }
                length
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "vuio",
            "http_read",
            |mut caller: Caller<'_, Host>, dst: i32, len: i32| {
                let body = caller.data_mut().body.take().unwrap_or_default();
                let memory = memory(&caller);
                let length = (len as usize).min(body.len());
                memory
                    .write(&mut caller, dst as usize, &body[..length])
                    .expect("destination is inside linear memory");
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "vuio",
            "http_read_at",
            |mut caller: Caller<'_, Host>, dst: i32, offset: i32, len: i32| -> i32 {
                let playlist = caller.data().playlist;
                let start = (offset as usize).min(playlist.len());
                let end = (start + len as usize).min(playlist.len());
                let memory = memory(&caller);
                memory
                    .write(&mut caller, dst as usize, &playlist[start..end])
                    .expect("destination is inside linear memory");
                (end - start) as i32
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "vuio",
            "playlist_entry",
            |mut caller: Caller<'_, Host>,
             _title: i32,
             title_len: i32,
             _url: i32,
             url_len: i32,
             _group: i32,
             group_len: i32| {
                // The real host would write a row here. Counting stands in for it so
                // the table shows the plugin system's cost, not the database's.
                let host = caller.data_mut();
                host.entries += 1;
                host.entry_bytes += (title_len + url_len + group_len) as usize;
            },
        )
        .unwrap();
    linker
}

struct Live {
    store: Store<Host>,
    memory: wasmi::Memory,
    alloc: TypedFunc<i32, i32>,
    refresh: TypedFunc<(i32, i32), i32>,
}

fn instantiate(
    engine: &Engine,
    module: &Module,
    options: &Options,
    playlist: &'static [u8],
) -> Live {
    let mut limits = StoreLimitsBuilder::new();
    if let Some(cap) = options.memory_cap {
        limits = limits.memory_size(cap);
    }
    let mut store = Store::new(
        engine,
        Host {
            playlist,
            body: None,
            streaming: options.streaming,
            entries: 0,
            entry_bytes: 0,
            limits: limits.build(),
        },
    );
    store.limiter(|host| &mut host.limits);
    let instance = linker(engine)
        .instantiate_and_start(&mut store, module)
        .expect("plugin instantiates");
    let memory = instance.get_memory(&store, "memory").unwrap();
    let alloc = instance
        .get_typed_func::<i32, i32>(&store, "alloc")
        .unwrap();
    let entry = if options.streaming {
        "refresh_streaming"
    } else {
        "refresh"
    };
    let refresh = instance
        .get_typed_func::<(i32, i32), i32>(&store, entry)
        .unwrap();
    Live {
        store,
        memory,
        alloc,
        refresh,
    }
}

const URL: &[u8] = b"https://iptv-org.github.io/iptv/countries/il.m3u";

fn refresh(live: &mut Live) -> String {
    let outcome = live
        .alloc
        .call(&mut live.store, URL.len() as i32)
        .and_then(|pointer| {
            live.memory
                .write(&mut live.store, pointer as usize, URL)
                .unwrap();
            live.refresh
                .call(&mut live.store, (pointer, URL.len() as i32))
        });
    match outcome {
        Ok(count) => format!("{count} entries"),
        Err(error) => format!("failed: {error}"),
    }
}

fn linear(live: &Live) -> String {
    format!(
        "linear memory {}",
        kib(live.memory.data_size(&live.store) as isize)
    )
}

pub fn run(mut options: Options) {
    let playlist: &'static [u8] = Vec::leak(std::mem::take(&mut options.playlist));
    let wasm_size = std::fs::metadata(&options.wasm).expect("plugin file").len();
    let report = Report::start(&format!(
        "wasmi 2.0.4, {:?}, {} ABI, `{}` ({} KiB), {} KiB playlist{}",
        options.mode,
        if options.streaming {
            "streaming"
        } else {
            "whole-body"
        },
        options
            .wasm
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
        wasm_size / 1024,
        playlist.len() / 1024,
        options.memory_cap.map_or(String::new(), |cap| format!(
            ", memory cap {} KiB",
            cap / 1024
        )),
    ));

    let mut config = Config::default();
    config.compilation_mode(options.mode);
    let engine = Engine::new(&config);
    report.row("Engine::new", "");

    let wasm = std::fs::read(&options.wasm).expect("read plugin");
    report.row("read the .wasm file", "");

    let module = Module::new(&engine, &wasm).expect("plugin is valid wasm");
    report.row("Module::new", "");

    drop(wasm);
    report.row("drop the .wasm bytes", "");

    let mut live = instantiate(&engine, &module, &options, playlist);
    report.row("instantiate (Linker + Store + Instance)", &linear(&live));

    for round in 1..=options.refreshes {
        let outcome = refresh(&mut live);
        let host = live.store.data();
        report.row(
            &format!("refresh #{round}"),
            &format!(
                "{outcome}; {} entries / {} delivered so far; {}",
                host.entries,
                kib(host.entry_bytes as isize),
                linear(&live)
            ),
        );
    }

    drop(live);
    report.row("drop Store + Instance (Module kept)", "");

    let mut again = instantiate(&engine, &module, &options, playlist);
    let outcome = refresh(&mut again);
    drop(again);
    report.row("instantiate, refresh, drop (instance per run)", &outcome);

    drop(module);
    drop(engine);
    report.row("drop Module + Engine", "");
    if options.vmmap {
        crate::measure::vmmap();
    }
}
