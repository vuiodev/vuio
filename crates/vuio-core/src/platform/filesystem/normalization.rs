use super::*;
use std::borrow::Cow;

pub trait PathNormalizer: Send + Sync {
    /// Convert any path to canonical database format (lowercase, absolute paths with forward slashes)
    fn to_canonical(&self, path: &Path) -> Result<String, PathNormalizationError>;

    /// Convert canonical format back to platform path
    fn canonical_to_platform(&self, canonical: &str) -> Result<PathBuf, PathNormalizationError>;

    /// Normalize path for database queries (same as to_canonical but with explicit intent)
    fn normalize_for_query(&self, path: &Path) -> Result<String, PathNormalizationError>;
}

/// Path normalization specific errors
#[derive(Error, Debug, Clone, PartialEq)]
pub enum PathNormalizationError {
    #[error("Invalid path format: {path}")]
    InvalidFormat { path: String },



    #[error("Path contains invalid characters: {path}")]
    InvalidCharacters { path: String },

    #[error("Path is too long: {path}")]
    PathTooLong { path: String },
}

/// The form `path` has in the index, for comparing a path from the filesystem
/// with a stored one.
///
/// Windows records are stored lowercased with forward slashes, while a directory
/// walk or a playlist yields the case on disk, so the two never match as they are.
/// Elsewhere the path is stored as the walk produced it, and is returned borrowed.
/// Purely lexical: it never touches the filesystem, so it is cheap enough to call
/// for every file of a scan.
pub(crate) fn index_form(path: &Path) -> Cow<'_, Path> {
    #[cfg(target_os = "windows")]
    if !is_stored_form(path) {
        if let Ok(canonical) = WindowsPathNormalizer::new().to_canonical(path) {
            return Cow::Owned(PathBuf::from(canonical));
        }
    }
    Cow::Borrowed(path)
}

/// Whether `path` is already lowercased with forward slashes and no repeated
/// separators, the form the index stores.
///
/// Only ASCII paths are checked here: a non-ASCII path may change under Unicode
/// lowercasing, so it takes the normalizer path instead. This is the common case
/// for stored paths and for paths already normalized earlier in a scan, and it
/// avoids allocating for them.
#[cfg(target_os = "windows")]
pub(crate) fn is_stored_form(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    if !text.is_ascii() {
        return false;
    }
    let bytes = text.as_bytes();
    let leading = bytes.iter().take_while(|&&byte| byte == b'/').count();
    if leading > 3 {
        return false;
    }
    if bytes.iter().any(|&byte| {
        byte == b'\\'
            || matches!(byte, 0 | b'<' | b'>' | b'"' | b'|' | b'?' | b'*')
            || byte.is_ascii_uppercase()
    }) {
        return false;
    }
    !bytes[leading..].windows(2).any(|pair| pair == b"//")
}

/// Normalize only the part of `path` below a stored-form root.
///
/// The recursive scan hands the walker a canonical root, so its entries carry
/// that root verbatim and only the relative part differs between the disk and
/// the index. This keeps the root out of the lowercasing and allocation done
/// for every file of a scan.
#[cfg(target_os = "windows")]
pub(crate) fn relative_index_form(path: &Path) -> Option<Cow<'_, Path>> {
    if is_stored_form(path) {
        return Some(Cow::Borrowed(path));
    }
    WindowsPathNormalizer::new()
        .to_canonical(path)
        .ok()
        .map(|canonical| Cow::Owned(PathBuf::from(canonical)))
}

/// Drop the `\\?\` that `std::fs::canonicalize` puts in front of every path on
/// Windows: `\\?\C:\Media` is `C:\Media`, and `\\?\UNC\server\share` is
/// `\\server\share`. Other verbatim paths, such as `\\?\Volume{…}`, have no plain
/// equivalent and are returned as they are.
fn strip_verbatim_prefix(path: &str) -> Cow<'_, str> {
    if let Some(share) = path.strip_prefix(r"\\?\UNC\") {
        return Cow::Owned(format!(r"\\{share}"));
    }
    match path.strip_prefix(r"\\?\") {
        Some(plain) if plain.as_bytes().get(1) == Some(&b':') => Cow::Borrowed(plain),
        _ => Cow::Borrowed(path),
    }
}

/// Windows-specific path normalizer implementation
pub struct WindowsPathNormalizer;

impl WindowsPathNormalizer {
    pub fn new() -> Self {
        Self
    }

    /// Convert Windows path to canonical format (lowercase, forward slashes)
    fn normalize_to_canonical(&self, path: &Path) -> Result<String, PathNormalizationError> {
        let path_str = path.to_string_lossy();
        let path_str = strip_verbatim_prefix(&path_str);

        // Validate path length
        if path_str.len() > 4096 {
            return Err(PathNormalizationError::PathTooLong {
                path: path_str.to_string(),
            });
        }

        // Check for invalid characters
        let invalid_chars = ['\0', '<', '>', '"', '|', '?', '*'];
        for &invalid_char in &invalid_chars {
            if path_str.contains(invalid_char) {
                return Err(PathNormalizationError::InvalidCharacters {
                    path: path_str.to_string(),
                });
            }
        }

        // Lowercase with Unicode's contextual rules, then fold separators and
        // collapse slash runs in the same allocation. `path_str.to_lowercase()`
        // rather than a per-character loop keeps context-sensitive mappings such
        // as Greek final sigma identical to the old implementation.
        let mut canonical = path_str.to_lowercase().into_bytes();

        let leading = canonical
            .iter()
            .take_while(|&&byte| byte == b'/' || byte == b'\\')
            .count();
        let mut read = 0;
        let mut write = 0;
        if leading > 0 {
            // The old repeated-replace loop kept a leading UNC `//` and, for
            // longer leading runs, left three slashes. Preserve that exactly;
            // every other run of separators becomes one `/`.
            let kept = leading.min(3);
            canonical[..kept].fill(b'/');
            write = kept;
            read = leading;
        }
        let mut previous_was_slash = write > 0;
        while read < canonical.len() {
            let byte = canonical[read];
            read += 1;
            if byte == b'/' || byte == b'\\' {
                if previous_was_slash {
                    continue;
                }
                canonical[write] = b'/';
                write += 1;
                previous_was_slash = true;
            } else {
                canonical[write] = byte;
                write += 1;
                previous_was_slash = false;
            }
        }
        canonical.truncate(write);
        let canonical = String::from_utf8(canonical)
            .expect("replacing and deduplicating ASCII slashes keeps UTF-8 valid");

        Ok(canonical)
    }

    /// Convert canonical format back to Windows path format
    fn canonical_to_windows(&self, canonical: &str) -> Result<PathBuf, PathNormalizationError> {
        if canonical.is_empty() {
            return Err(PathNormalizationError::InvalidFormat {
                path: canonical.to_string(),
            });
        }

        // Convert forward slashes back to backslashes
        let windows_path = canonical.replace('/', "\\");

        // Handle UNC paths
        if windows_path.starts_with("\\\\") {
            return Ok(PathBuf::from(windows_path));
        }

        // Handle drive letter paths
        if windows_path.len() >= 2 && windows_path.chars().nth(1) == Some(':') {
            // Ensure drive letter is uppercase for consistency
            let mut chars: Vec<char> = windows_path.chars().collect();
            if let Some(first_char) = chars.get_mut(0) {
                *first_char = first_char.to_ascii_uppercase();
            }
            let normalized_windows: String = chars.into_iter().collect();
            return Ok(PathBuf::from(normalized_windows));
        }

        // For other paths, return as-is
        Ok(PathBuf::from(windows_path))
    }
}

impl PathNormalizer for WindowsPathNormalizer {
    fn to_canonical(&self, path: &Path) -> Result<String, PathNormalizationError> {
        self.normalize_to_canonical(path)
    }

    fn canonical_to_platform(&self, canonical: &str) -> Result<PathBuf, PathNormalizationError> {
        self.canonical_to_windows(canonical)
    }

    fn normalize_for_query(&self, path: &Path) -> Result<String, PathNormalizationError> {
        // Same as to_canonical - explicit method for query context
        self.normalize_to_canonical(path)
    }
}

/// Unix/macOS path normalizer that preserves case sensitivity
#[derive(Debug, Clone)]
pub struct UnixPathNormalizer;

impl UnixPathNormalizer {
    pub fn new() -> Self {
        Self
    }

    /// Convert Unix path to canonical format (preserves case, uses forward slashes, and resolves symlinks/private paths)
    fn normalize_to_canonical(&self, path: &Path) -> Result<String, PathNormalizationError> {
        let path_str = path.to_string_lossy();

        // Validate path length
        if path_str.len() > 4096 {
            return Err(PathNormalizationError::PathTooLong {
                path: path_str.to_string(),
            });
        }

        // Check for null bytes (invalid on Unix)
        if path_str.contains('\0') {
            return Err(PathNormalizationError::InvalidCharacters {
                path: path_str.to_string(),
            });
        }

        // On Unix/macOS, we resolve symlinks (e.g. /var -> /private/var) to ensure consistency
        // between the initial scanner paths and directory watcher events.
        // If the path itself does not exist (e.g., a Deleted event), we resolve the longest
        // existing parent directory prefix and append the remaining components.
        let mut resolved_path = std::path::PathBuf::new();
        let mut components = Vec::new();
        let mut current = path;

        while !current.as_os_str().is_empty() {
            if let Ok(canonical) = std::fs::canonicalize(current) {
                resolved_path = canonical;
                break;
            }
            if let Some(parent) = current.parent() {
                if let Some(file_name) = current.file_name() {
                    components.push(file_name);
                }
                current = parent;
            } else {
                break;
            }
        }

        let final_path = if resolved_path.as_os_str().is_empty() {
            path.to_path_buf()
        } else {
            let mut p = resolved_path;
            for comp in components.into_iter().rev() {
                p.push(comp);
            }
            p
        };

        let canonical = final_path.to_string_lossy().to_string();
        Ok(canonical)
    }

    /// Convert canonical format back to Unix path format
    fn canonical_to_unix(&self, canonical: &str) -> Result<PathBuf, PathNormalizationError> {
        if canonical.is_empty() {
            return Err(PathNormalizationError::InvalidFormat {
                path: canonical.to_string(),
            });
        }

        // Unix canonical format is already the correct format
        Ok(PathBuf::from(canonical))
    }
}

impl Default for UnixPathNormalizer {
    fn default() -> Self {
        Self::new()
    }
}

impl PathNormalizer for UnixPathNormalizer {
    fn to_canonical(&self, path: &Path) -> Result<String, PathNormalizationError> {
        self.normalize_to_canonical(path)
    }

    fn canonical_to_platform(&self, canonical: &str) -> Result<PathBuf, PathNormalizationError> {
        self.canonical_to_unix(canonical)
    }

    fn normalize_for_query(&self, path: &Path) -> Result<String, PathNormalizationError> {
        // Same as to_canonical - explicit method for query context
        self.normalize_to_canonical(path)
    }
}

impl Default for WindowsPathNormalizer {
    fn default() -> Self {
        Self::new()
    }
}

/// Create a platform-specific path normalizer
pub fn create_platform_path_normalizer() -> Box<dyn PathNormalizer> {
    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsPathNormalizer::new())
    }

    #[cfg(not(target_os = "windows"))]
    {
        Box::new(UnixPathNormalizer::new())
    }
}
