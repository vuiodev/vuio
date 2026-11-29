//! A remote-playlist plugin, as issue #68 would need one.
//!
//! The host owns the network and the database; the plugin owns the policy.
//! It asks the host to fetch a URL, parses the M3U it gets back, and hands each
//! channel to the host one at a time, so no second copy of the list is built in
//! linear memory. Plain `std`; the `regex` feature adds one ordinary dependency
//! to show what that does to a plugin's size.
//!
//! Two entry points, because how the body crosses the boundary is the largest
//! memory decision in the whole design:
//!
//! - `refresh` copies the whole body into linear memory, then parses it. Linear
//!   memory can never shrink, so the instance keeps that size until it is dropped.
//! - `refresh_streaming` reads the body 16 KiB at a time and parses as it goes,
//!   so linear memory stays the same size whatever the playlist weighs.
//!
//! ABI (pointers are offsets into this module's linear memory):
//!
//! - import `vuio.http_get(url, url_len) -> i32`: fetch, return the body length
//!   or a negative error.
//! - import `vuio.http_read(dst, len)`: copy the whole body into `dst`.
//! - import `vuio.http_read_at(dst, offset, len) -> i32`: copy up to `len` bytes
//!   from `offset`, returning how many; 0 at the end.
//! - import `vuio.playlist_entry(title, title_len, url, url_len, group, group_len)`.
//! - export `alloc(len) -> ptr` / `dealloc(ptr, len)`.
//! - export `refresh(url, url_len) -> i32` and `refresh_streaming(url, url_len) -> i32`:
//!   the number of entries kept, or a negative error.

#[link(wasm_import_module = "vuio")]
extern "C" {
    fn http_get(url: *const u8, url_len: usize) -> i32;
    fn http_read(dst: *mut u8, len: usize);
    fn http_read_at(dst: *mut u8, offset: usize, len: usize) -> i32;
    fn playlist_entry(
        title: *const u8,
        title_len: usize,
        url: *const u8,
        url_len: usize,
        group: *const u8,
        group_len: usize,
    );
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len);
    let pointer = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    pointer
}

/// # Safety
/// `pointer` and `len` must come from a previous `alloc`.
#[no_mangle]
pub unsafe extern "C" fn dealloc(pointer: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(pointer, 0, len));
}

/// # Safety
/// `url` must point at `url_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn refresh(url: *const u8, url_len: usize) -> i32 {
    let length = http_get(url, url_len);
    if length < 0 {
        return length;
    }
    let mut body = vec![0u8; length as usize];
    http_read(body.as_mut_ptr(), body.len());
    let mut parser = Parser::new();
    for line in body.split(|&byte| byte == b'\n') {
        parser.line(line);
    }
    parser.kept
}

/// # Safety
/// `url` must point at `url_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn refresh_streaming(url: *const u8, url_len: usize) -> i32 {
    let length = http_get(url, url_len);
    if length < 0 {
        return length;
    }
    let mut chunk = vec![0u8; 16 * 1024];
    // The tail of the previous chunk that did not end in a newline yet.
    let mut carry = Vec::new();
    let mut parser = Parser::new();
    let mut offset = 0;
    loop {
        let read = http_read_at(chunk.as_mut_ptr(), offset, chunk.len());
        if read <= 0 {
            break;
        }
        offset += read as usize;
        carry.extend_from_slice(&chunk[..read as usize]);
        let mut start = 0;
        while let Some(end) = carry[start..].iter().position(|&byte| byte == b'\n') {
            parser.line(&carry[start..start + end]);
            start += end + 1;
        }
        carry.drain(..start);
    }
    parser.line(&carry);
    parser.kept
}

/// Extended M3U, one line at a time: `#EXTINF:<duration> <attributes>,<title>`
/// followed by the stream URL. The info line is owned because, when streaming,
/// its chunk may be gone by the time the URL line arrives.
struct Parser {
    pending: Option<(String, String)>,
    kept: i32,
    #[cfg(feature = "regex")]
    keep: regex::Regex,
}

impl Parser {
    fn new() -> Self {
        Self {
            pending: None,
            kept: 0,
            #[cfg(feature = "regex")]
            keep: regex::Regex::new(r"(?i)\b(news|sports?|kids|music)\b").unwrap(),
        }
    }

    fn line(&mut self, line: &[u8]) {
        let Ok(line) = std::str::from_utf8(line) else {
            return;
        };
        let line = line.trim();
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let title = info.rsplit_once(',').map_or("", |(_, title)| title.trim());
            let group = attribute(info, "group-title").unwrap_or("");
            self.pending = Some((title.to_owned(), group.to_owned()));
            return;
        }
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let (title, group) = self.pending.take().unwrap_or_default();
        #[cfg(feature = "regex")]
        if !self.keep.is_match(&group) {
            return;
        }
        let title = if title.is_empty() { line } else { &title };
        unsafe {
            playlist_entry(
                title.as_ptr(),
                title.len(),
                line.as_ptr(),
                line.len(),
                group.as_ptr(),
                group.len(),
            );
        }
        self.kept += 1;
    }
}

fn attribute<'a>(info: &'a str, name: &str) -> Option<&'a str> {
    let at = info.find(name)?;
    let rest = info[at + name.len()..].strip_prefix("=\"")?;
    Some(&rest[..rest.find('"')?])
}
