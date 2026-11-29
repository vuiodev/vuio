//! What a stage cost: heap bytes from a counting allocator, and the process
//! footprint as the OS reports it.
//!
//! The heap numbers are exact and portable — the same allocations happen on
//! Linux and macOS. The footprint is what decides whether VuIO stays near its
//! 10 MB target, but it is platform-specific and lags frees (a malloc zone keeps
//! freed pages until it decides to return them).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

pub struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

fn grew(bytes: usize) {
    let now = LIVE.fetch_add(bytes as isize, Relaxed) + bytes as isize;
    PEAK.fetch_max(now, Relaxed);
}

fn shrank(bytes: usize) {
    LIVE.fetch_sub(bytes as isize, Relaxed);
}

// Every method forwards to `System`. `alloc_zeroed` in particular must, because
// the default implementation writes the zeros itself, which would make wasmi's
// lazily-zeroed linear memory resident and overstate its cost.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc(layout);
        if !pointer.is_null() {
            grew(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc_zeroed(layout);
        if !pointer.is_null() {
            grew(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout);
        shrank(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = System.realloc(pointer, layout, new_size);
        if !moved.is_null() {
            if new_size > layout.size() {
                grew(new_size - layout.size());
            } else {
                shrank(layout.size() - new_size);
            }
        }
        moved
    }
}

/// Live heap bytes right now.
pub fn live() -> isize {
    LIVE.load(Relaxed)
}

/// Start a new peak window at the current live size.
pub fn reset_peak() {
    PEAK.store(LIVE.load(Relaxed), Relaxed);
}

/// The highest live size since [`reset_peak`].
pub fn peak() -> isize {
    PEAK.load(Relaxed)
}

/// (current, lifetime maximum) physical footprint in bytes.
///
/// macOS: `phys_footprint`, the number Activity Monitor and `footprint` show —
/// dirty and compressed memory, not clean file-backed code pages. Linux: VmRSS
/// and VmHWM, which do count touched code pages.
pub fn footprint() -> (u64, u64) {
    #[cfg(target_os = "macos")]
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        );
        if status == 0 {
            return (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint);
        }
        (0, 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|rest| {
                    rest.trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
                .map_or(0, |kib| kib * 1024)
        };
        (field("VmRSS:"), field("VmHWM:"))
    }
}

/// On macOS, print this process's `vmmap --summary`: which regions hold the
/// footprint. Freed large blocks stay resident as "Malloc Large (empty)", which
/// is why the footprint column keeps its high-water mark after a drop.
#[cfg_attr(not(feature = "wasmi"), allow(dead_code))]
pub fn vmmap() {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("vmmap")
            .args(["--summary", &std::process::id().to_string()])
            .output();
        if let Ok(output) = output {
            println!("\n```");
            let text = String::from_utf8_lossy(&output.stdout);
            // How much of this executable's own code is resident: the pages the
            // run executed. Linux counts these in RSS; macOS's footprint does not.
            if let Ok(listing) = std::process::Command::new("vmmap")
                .arg(std::process::id().to_string())
                .output()
            {
                let me = std::env::current_exe().unwrap_or_default();
                let me = me.to_string_lossy();
                for line in String::from_utf8_lossy(&listing.stdout).lines() {
                    if line.starts_with("__TEXT") && line.ends_with(me.as_ref()) {
                        println!("own code: {line}");
                    }
                }
            }
            // Everything from the footprint lines on: the region table and the
            // malloc zones, without the process header.
            let start = text.find("Physical footprint:").unwrap_or(0);
            print!("{}", &text[start..]);
            println!("```");
        }
    }
}

/// One row of a stage table.
pub struct Report {
    baseline_heap: isize,
    baseline_footprint: u64,
    /// When the previous row was printed, for each stage's wall time.
    last: std::cell::Cell<std::time::Instant>,
}

impl Report {
    /// Fix the baseline every later row is measured against, and print the header.
    pub fn start(title: &str) -> Self {
        let (footprint, _) = footprint();
        println!("\n## {title}\n");
        println!(
            "| stage | heap live Δ | heap peak Δ (stage) | footprint Δ | footprint peak Δ | time | extra |"
        );
        println!("|---|---:|---:|---:|---:|---:|---|");
        reset_peak();
        Self {
            baseline_heap: live(),
            baseline_footprint: footprint,
            last: std::cell::Cell::new(std::time::Instant::now()),
        }
    }

    /// Print the cost of the stage that just ended, and start the next one.
    pub fn row(&self, stage: &str, extra: &str) {
        let elapsed = self.last.get().elapsed();
        let (footprint, footprint_peak) = footprint();
        println!(
            "| {stage} | {} | {} | {} | {} | {} | {extra} |",
            kib(live() - self.baseline_heap),
            kib(peak() - self.baseline_heap),
            kib(footprint as isize - self.baseline_footprint as isize),
            kib(footprint_peak as isize - self.baseline_footprint as isize),
            duration(elapsed),
        );
        reset_peak();
        self.last.set(std::time::Instant::now());
    }
}

fn duration(elapsed: std::time::Duration) -> String {
    let micros = elapsed.as_secs_f64() * 1e6;
    if micros < 1_000.0 {
        format!("{micros:.0} µs")
    } else {
        format!("{:.1} ms", micros / 1_000.0)
    }
}

pub fn kib(bytes: isize) -> String {
    format!("{:.1} KiB", bytes as f64 / 1024.0)
}
