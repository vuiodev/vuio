//! Measures what a wasmi plugin system — and the HTTP client a remote-playlist
//! plugin would call through — would add to VuIO's memory. See ../README.md.

// The measurement helpers are only all used once a measured feature is on.
#![cfg_attr(
    not(any(feature = "wasmi", feature = "http", feature = "vuio")),
    allow(dead_code)
)]

#[cfg(feature = "http")]
mod http;
#[cfg(feature = "vuio")]
mod insitu;
mod measure;
#[cfg(feature = "wasmi")]
mod plugin;

#[global_allocator]
static ALLOCATOR: measure::Counting = measure::Counting;

const USAGE: &str = "usage:
  plugin-host idle
  plugin-host wasmi <plugin.wasm> <playlist.m3u> [--mode eager|lazy-translation|lazy]
                    [--refreshes N] [--memory-cap-kib N] [--stream] [--vmmap]
  plugin-host http <url>... [--roots bundle.pem] [--no-pool]
  plugin-host insitu <scratch-dir> [<plugin.wasm> <playlist.m3u>] [<url>]";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2)
}

/// The value after `--name`, if the flag is present.
fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == name)?;
    Some(
        args.get(at + 1)
            .map(String::as_str)
            .unwrap_or_else(|| usage()),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // The binary doing nothing: its own footprint, to subtract.
        Some("idle") => {
            let (footprint, peak) = measure::footprint();
            println!(
                "idle: footprint {} (peak {}), heap {}",
                measure::kib(footprint as isize),
                measure::kib(peak as isize),
                measure::kib(measure::live())
            );
        }
        #[cfg(feature = "wasmi")]
        Some("wasmi") => {
            let [_, wasm, playlist, rest @ ..] = args.as_slice() else {
                usage()
            };
            let mode = match flag(rest, "--mode") {
                None | Some("lazy-translation") => wasmi::CompilationMode::LazyTranslation,
                Some("eager") => wasmi::CompilationMode::Eager,
                Some("lazy") => wasmi::CompilationMode::Lazy,
                Some(_) => usage(),
            };
            let number =
                |name| flag(rest, name).map(|n| n.parse::<usize>().unwrap_or_else(|_| usage()));
            plugin::run(plugin::Options {
                wasm: wasm.into(),
                playlist: std::fs::read(playlist).expect("read playlist"),
                mode,
                refreshes: number("--refreshes").unwrap_or(2),
                memory_cap: number("--memory-cap-kib").map(|kib| kib * 1024),
                streaming: rest.iter().any(|arg| arg == "--stream"),
                vmmap: rest.iter().any(|arg| arg == "--vmmap"),
            });
        }
        #[cfg(feature = "http")]
        Some("http") => {
            let rest = &args[1..];
            let roots = flag(rest, "--roots").map(std::path::PathBuf::from);
            let urls: Vec<String> = rest
                .iter()
                .filter(|arg| arg.starts_with("http"))
                .cloned()
                .collect();
            if urls.is_empty() {
                usage()
            }
            http::run(http::Options {
                urls,
                roots,
                no_pool: rest.iter().any(|arg| arg == "--no-pool"),
            });
        }
        #[cfg(feature = "vuio")]
        Some("insitu") => {
            let Some(scratch) = args.get(1) else { usage() };
            #[allow(unused_mut, unused_variables)]
            let mut rest = args[2..].iter();
            insitu::run(insitu::Options {
                scratch: scratch.into(),
                #[cfg(feature = "wasmi")]
                wasm: rest.next().unwrap_or_else(|| usage()).into(),
                #[cfg(feature = "wasmi")]
                playlist: rest.next().unwrap_or_else(|| usage()).into(),
                #[cfg(feature = "http")]
                url: rest.next().unwrap_or_else(|| usage()).clone(),
            });
        }
        _ => usage(),
    }
}
