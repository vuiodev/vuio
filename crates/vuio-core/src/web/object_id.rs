//! How folder names and tag values are spelled inside an object id.
//!
//! A folder's id is its path inside the library, one segment per folder:
//! `video/Movies/Andy%27s Adventures`. Each name is percent-encoded, so an id
//! never holds `'`, `&`, `<`, `>` or `"` and nothing in it needs XML escaping.
//! A control point that escapes the id on the way back, as XML requires
//! (issue #74), and one that does not, send the same bytes. Only those ASCII
//! characters (and `%`, `/`, `!`, `?`, `#` and controls) are encoded: non-ASCII
//! names stay readable, as `video/Фильмы` rather than `video/%D0%A4...`.
//!
//! Decoding leaves anything that is not `%XX` alone, so an id minted before
//! folder names were encoded, `video/Andy's Adventures`, still resolves.
//!
//! ## Library markers
//!
//! With more than one library the first segment says which one:
//! `video/d1/Movies` is `Movies` in the second configured library. A folder
//! really called `d1` used to read as that marker and open the library instead
//! of itself. The encoder now writes such a name's `d` as `%64` (`video/%641`),
//! so a bare `d<digits>` segment is always a marker and a folder is always
//! itself. Names that merely start with one, like `d1 Extras`, never collided
//! and are left alone.

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use std::path::{Component, Path, PathBuf};

/// Characters that must not survive into an object id verbatim.
///
/// `/` is the path separator, `%` is the escape itself, and `!` introduces a
/// structural segment in the music tree. The rest are escaped because they are
/// awkward inside XML attributes and URLs even though the writer escapes XML.
const ID_SEGMENT: &AsciiSet = &CONTROLS
    .add(b'%')
    .add(b'/')
    .add(b'!')
    .add(b'?')
    .add(b'#')
    .add(b'&')
    .add(b'"')
    .add(b'\'')
    .add(b'<')
    .add(b'>');

/// Encode a tag value as one segment, non-ASCII included. Music ids have always
/// been spelled this way, so it stays as it is.
pub(crate) fn encode_segment(value: &str) -> String {
    utf8_percent_encode(value, ID_SEGMENT).to_string()
}

/// Undo [`encode_segment`] or [`encode_folder_segment`]. Text that is not an
/// escape passes through, which is what keeps unencoded ids working.
pub(crate) fn decode_segment(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

/// Encode a folder name as one segment of its id: the escaped ASCII characters
/// only, plus the `d` of a name that would read as a library marker.
pub(crate) fn encode_folder_segment(name: &str) -> String {
    if let Some(digits) = library_digits(name) {
        return format!("%64{digits}");
    }
    let mut encoded = String::with_capacity(name.len());
    let mut buffer = [0_u8; 4];
    for character in name.chars() {
        if character.is_ascii() {
            encoded.extend(utf8_percent_encode(
                character.encode_utf8(&mut buffer),
                ID_SEGMENT,
            ));
        } else {
            encoded.push(character);
        }
    }
    encoded
}

/// The digits of a segment spelled exactly `d<digits>`.
fn library_digits(segment: &str) -> Option<&str> {
    segment
        .strip_prefix('d')
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Where a folder id points: a configured library, or the primary one when the
/// id names none, and the path inside it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FolderPath {
    /// Index into the configured libraries, already checked against their count.
    pub(crate) library: Option<usize>,
    /// Decoded, and only ever plain names: no `..`, no root, no drive.
    pub(crate) relative: PathBuf,
}

impl FolderPath {
    /// Read the part of a folder id after its `video`/`image`/`audio/folders`
    /// prefix. A leading `d<n>` names library `n` when there are more than `n`
    /// libraries; otherwise it is an old id's folder name and is kept as one.
    ///
    /// `None` when a segment decodes to something that is not a single folder
    /// name (`..`, `a/b`, `C:`): no listing ever minted it, so it is refused
    /// rather than joined onto a library path.
    pub(crate) fn parse(path: &str, libraries: usize) -> Option<Self> {
        let mut segments = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .peekable();
        let library = segments
            .peek()
            .and_then(|first| library_digits(first))
            .and_then(|digits| digits.parse::<usize>().ok())
            .filter(|&index| index < libraries);
        if library.is_some() {
            segments.next();
        }

        let mut relative = PathBuf::new();
        for segment in segments {
            let name = decode_segment(segment);
            let mut components = Path::new(&name).components();
            match (components.next(), components.next()) {
                (Some(Component::Normal(_)), None) => relative.push(&name),
                _ => return None,
            }
        }
        Some(Self { library, relative })
    }

    /// The folder on disk, given the library its id names (or the primary one).
    pub(crate) fn under(&self, library_root: PathBuf) -> PathBuf {
        if self.relative.as_os_str().is_empty() {
            library_root
        } else {
            library_root.join(&self.relative)
        }
    }

    /// The folder's own name, or `None` for a library's root.
    pub(crate) fn name(&self) -> Option<String> {
        self.relative
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(path: &str, libraries: usize) -> Option<(Option<usize>, String)> {
        FolderPath::parse(path, libraries).map(|folder| {
            (
                folder.library,
                folder.relative.to_string_lossy().replace('\\', "/"),
            )
        })
    }

    #[test]
    fn folder_names_encode_only_what_xml_and_ids_cannot_carry() {
        assert_eq!(encode_folder_segment("Movies"), "Movies");
        assert_eq!(encode_folder_segment("potty viewing"), "potty viewing");
        assert_eq!(
            encode_folder_segment("Andy's Adventures"),
            "Andy%27s Adventures"
        );
        assert_eq!(
            encode_folder_segment(r#"Tom & Jerry <"Best"> 100%"#),
            "Tom %26 Jerry %3C%22Best%22%3E 100%25"
        );
        assert_eq!(encode_folder_segment("AC/DC!?#"), "AC%2FDC%21%3F%23");
        assert_eq!(encode_folder_segment("Фильмы 🎬 Füßen"), "Фильмы 🎬 Füßen");
    }

    #[test]
    fn folder_names_that_look_like_library_markers_are_escaped() {
        assert_eq!(encode_folder_segment("d0"), "%640");
        assert_eq!(encode_folder_segment("d12"), "%6412");
        // Only an exact `d<digits>` can be mistaken for a marker.
        for name in ["d", "dx", "d1 Extras", "d1a", "D1", "dvd"] {
            assert_eq!(encode_folder_segment(name), name);
        }
    }

    #[test]
    fn library_markers_name_a_library_only_when_it_exists() {
        assert_eq!(parse("d0", 2), Some((Some(0), String::new())));
        assert_eq!(
            parse("d1/Movies/Action", 2),
            Some((Some(1), "Movies/Action".into()))
        );
        assert_eq!(parse("d0/", 2), Some((Some(0), String::new())));
        assert_eq!(parse("", 2), Some((None, String::new())));
        // No such library: an old id whose folder is really called `d5`.
        assert_eq!(parse("d5/x", 2), Some((None, "d5/x".into())));
        assert_eq!(
            parse("d99999999999999999999999", 2),
            Some((None, "d99999999999999999999999".into()))
        );
        // A marker must be the whole segment.
        assert_eq!(parse("d1 Extras", 2), Some((None, "d1 Extras".into())));
        assert_eq!(parse("d1a/b", 2), Some((None, "d1a/b".into())));
        // A marker only ever leads the path.
        assert_eq!(parse("Movies/d1", 2), Some((None, "Movies/d1".into())));
    }

    #[test]
    fn encoded_folders_round_trip_even_when_named_like_markers() {
        for name in [
            "d0",
            "d1",
            "Andy's Adventures",
            "Tom & Jerry",
            "100% <Pure>",
            "Фильмы",
            "AC/DC? no: AC%2FDC",
        ] {
            let encoded = encode_folder_segment(name);
            let decoded = parse(&format!("{encoded}/{encoded}"), 2);
            let expected = if name.contains('/') {
                // A `/` inside a name cannot exist on disk; decoding it into a
                // path component would be a different folder, so it is refused.
                None
            } else {
                Some((None, format!("{name}/{name}")))
            };
            assert_eq!(decoded, expected, "{name} -> {encoded}");
        }
    }

    #[test]
    fn old_unencoded_ids_still_resolve() {
        assert_eq!(
            parse("potty viewing/Andy's Adventures", 1),
            Some((None, "potty viewing/Andy's Adventures".into()))
        );
        assert_eq!(parse("Tom & Jerry", 1), Some((None, "Tom & Jerry".into())));
    }

    #[test]
    fn segments_that_are_not_folder_names_are_refused() {
        for path in ["..", "a/../b", "%2E%2E", "a/%2e%2e/b", ".", "a%2Fb"] {
            assert_eq!(parse(path, 1), None, "{path}");
        }
        #[cfg(windows)]
        for path in ["C:", "a/C%3A", "a%5Cb"] {
            assert_eq!(parse(path, 1), None, "{path}");
        }
    }

    #[test]
    fn folder_name_is_the_last_decoded_segment() {
        let folder = FolderPath::parse("d1/Kids/Andy%27s Adventures", 2).unwrap();
        assert_eq!(folder.name().as_deref(), Some("Andy's Adventures"));
        assert_eq!(FolderPath::parse("d1", 2).unwrap().name(), None);
    }

    #[test]
    fn folder_names_survive_every_alignment() {
        for sample in crate::unicode_corpus::alignment_sweep() {
            if sample.is_empty() || sample.contains('/') {
                continue;
            }
            let encoded = encode_folder_segment(&sample);
            assert!(
                !encoded.contains(['\'', '&', '<', '>', '"']),
                "{sample:?} -> {encoded}"
            );
            assert_eq!(
                parse(&encoded, 1),
                Some((None, sample.clone())),
                "{sample:?} -> {encoded}"
            );
        }
    }
}
