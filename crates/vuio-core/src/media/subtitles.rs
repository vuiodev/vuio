//! Discovery of sidecar SRT subtitle files for a media item.
//!
//! Sidecars live beside the media file or in one of the subtitle subfolders
//! below it (`Subs/`, `Subtitles/`, `SRT/`, a language-named folder, and so
//! on). Names may be the media stem itself (`Movie.srt`) or carry language and
//! flag tokens (`Movie.en.srt`, `Movie.pt-BR.forced.srt`,
//! `Subtitles/English/Movie.srt`). Every candidate is matched against the
//! media name, so unrelated `.srt` files sharing a directory are ignored.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// Maximum nesting below the media directory explored inside a subtitle
/// folder. Covers `Subs/English/Movie.srt` and a little beyond without letting
/// a stray directory tree turn one directory read into a full walk.
const MAX_SUBTITLE_DEPTH: usize = 4;

/// Upper bound on directory entries inspected for one media directory. A
/// season folder's subtitle tree sits far below it; a pathological directory
/// does not stall a scan or a request.
const MAX_SCAN_ENTRIES: usize = 50_000;

/// A language spoken by a sidecar subtitle, keyed by its canonical lower-case
/// code. Aliases cover common ISO 639-2 codes and English/local language names.
struct LanguageDef {
    code: &'static str,
    label: &'static str,
    aliases: &'static [&'static str],
}

const LANGUAGES: &[LanguageDef] = &[
    LanguageDef { code: "en", label: "English", aliases: &["eng", "english"] },
    LanguageDef {
        code: "es",
        label: "Spanish",
        aliases: &["spa", "spanish", "espanol", "español", "castellano"],
    },
    LanguageDef {
        code: "fr",
        label: "French",
        aliases: &["fre", "fra", "french", "francais", "français"],
    },
    LanguageDef {
        code: "de",
        label: "German",
        aliases: &["ger", "deu", "german", "deutsch"],
    },
    LanguageDef { code: "it", label: "Italian", aliases: &["ita", "italian", "italiano"] },
    LanguageDef {
        code: "pt",
        label: "Portuguese",
        aliases: &["por", "portuguese", "portugues", "português"],
    },
    LanguageDef {
        code: "pt-br",
        label: "Portuguese (Brazil)",
        aliases: &["brazilian", "brazilianportuguese"],
    },
    LanguageDef {
        code: "ru",
        label: "Russian",
        aliases: &["rus", "russian", "russkiy", "русский"],
    },
    LanguageDef {
        code: "uk",
        label: "Ukrainian",
        aliases: &["ukr", "ukrainian", "українська"],
    },
    LanguageDef { code: "pl", label: "Polish", aliases: &["pol", "polish", "polski"] },
    LanguageDef {
        code: "nl",
        label: "Dutch",
        aliases: &["dut", "nld", "dutch", "nederlands"],
    },
    LanguageDef {
        code: "sv",
        label: "Swedish",
        aliases: &["swe", "swedish", "svenska"],
    },
    LanguageDef {
        code: "no",
        label: "Norwegian",
        aliases: &["nor", "norwegian", "norsk"],
    },
    LanguageDef { code: "da", label: "Danish", aliases: &["dan", "danish", "dansk"] },
    LanguageDef { code: "fi", label: "Finnish", aliases: &["fin", "finnish", "suomi"] },
    LanguageDef { code: "tr", label: "Turkish", aliases: &["tur", "turkish", "turkce", "türkçe"] },
    LanguageDef {
        code: "ar",
        label: "Arabic",
        aliases: &["ara", "arabic", "العربية"],
    },
    LanguageDef { code: "he", label: "Hebrew", aliases: &["heb", "iw", "hebrew", "עברית"] },
    LanguageDef { code: "hi", label: "Hindi", aliases: &["hin", "hindi", "हिन्दी", "हिंदी"] },
    LanguageDef { code: "ta", label: "Tamil", aliases: &["tam", "tamil", "தமிழ்"] },
    LanguageDef { code: "te", label: "Telugu", aliases: &["tel", "telugu", "తెలుగు"] },
    LanguageDef {
        code: "zh",
        label: "Chinese",
        aliases: &["zho", "chi", "chinese", "mandarin", "cantonese", "中文", "简体中文", "繁體中文"],
    },
    LanguageDef { code: "ja", label: "Japanese", aliases: &["jpn", "japanese", "日本語"] },
    LanguageDef { code: "ko", label: "Korean", aliases: &["kor", "korean", "한국어"] },
    LanguageDef { code: "el", label: "Greek", aliases: &["ell", "gre", "greek", "ελληνικά"] },
    LanguageDef { code: "cs", label: "Czech", aliases: &["ces", "cze", "czech", "cestina", "čeština"] },
    LanguageDef { code: "sk", label: "Slovak", aliases: &["slk", "slo", "slovak", "slovencina", "slovenčina"] },
    LanguageDef { code: "hu", label: "Hungarian", aliases: &["hun", "hungarian", "magyar"] },
    LanguageDef { code: "ro", label: "Romanian", aliases: &["ron", "rum", "romanian", "romana", "română"] },
    LanguageDef { code: "bg", label: "Bulgarian", aliases: &["bul", "bulgarian", "български"] },
    LanguageDef { code: "sr", label: "Serbian", aliases: &["srp", "serbian", "srpski", "српски"] },
    LanguageDef { code: "hr", label: "Croatian", aliases: &["hrv", "croatian", "hrvatski"] },
    LanguageDef { code: "sl", label: "Slovenian", aliases: &["slv", "slovenian", "slovenscina", "slovenščina"] },
    LanguageDef { code: "bs", label: "Bosnian", aliases: &["bos", "bosnian", "bosanski"] },
    LanguageDef { code: "sq", label: "Albanian", aliases: &["sqi", "alb", "albanian", "shqip"] },
    LanguageDef { code: "mk", label: "Macedonian", aliases: &["mkd", "mac", "macedonian", "македонски"] },
    LanguageDef { code: "fa", label: "Persian", aliases: &["fas", "per", "persian", "farsi", "فارسی"] },
    LanguageDef { code: "ur", label: "Urdu", aliases: &["urd", "urdu", "اردو"] },
    LanguageDef { code: "bn", label: "Bengali", aliases: &["ben", "bengali", "bangla", "বাংলা"] },
    LanguageDef { code: "vi", label: "Vietnamese", aliases: &["vie", "vietnamese", "tieng viet", "tiếng việt"] },
    LanguageDef { code: "th", label: "Thai", aliases: &["tha", "thai", "ไทย"] },
    LanguageDef { code: "id", label: "Indonesian", aliases: &["ind", "indonesian", "bahasa indonesia"] },
    LanguageDef { code: "ms", label: "Malay", aliases: &["msa", "may", "malay", "bahasa melayu"] },
    LanguageDef { code: "tl", label: "Tagalog", aliases: &["tgl", "tagalog", "filipino", "fil"] },
    LanguageDef { code: "ca", label: "Catalan", aliases: &["cat", "catalan", "catala", "català"] },
    LanguageDef { code: "gl", label: "Galician", aliases: &["glg", "galician", "galego"] },
    LanguageDef { code: "eu", label: "Basque", aliases: &["eus", "baq", "basque", "euskara"] },
    LanguageDef { code: "is", label: "Icelandic", aliases: &["isl", "ice", "icelandic", "islenska", "íslenska"] },
    LanguageDef { code: "lt", label: "Lithuanian", aliases: &["lit", "lithuanian", "lietuviu", "lietuvių"] },
    LanguageDef { code: "lv", label: "Latvian", aliases: &["lav", "latvian", "latviesu", "latviešu"] },
    LanguageDef { code: "et", label: "Estonian", aliases: &["est", "estonian", "eesti"] },
    LanguageDef { code: "ka", label: "Georgian", aliases: &["kat", "geo", "georgian", "ქართული"] },
    LanguageDef { code: "hy", label: "Armenian", aliases: &["hye", "arm", "armenian", "հայերեն"] },
    LanguageDef { code: "az", label: "Azerbaijani", aliases: &["aze", "azerbaijani", "azerbaycanca", "azərbaycan"] },
    LanguageDef { code: "kk", label: "Kazakh", aliases: &["kaz", "kazakh", "қазақша"] },
    LanguageDef { code: "uz", label: "Uzbek", aliases: &["uzb", "uzbek", "o'zbek"] },
    LanguageDef { code: "my", label: "Burmese", aliases: &["mya", "bur", "burmese", "မြန်မာ"] },
    LanguageDef { code: "km", label: "Khmer", aliases: &["khm", "khmer", "ខ្មែរ"] },
    LanguageDef { code: "lo", label: "Lao", aliases: &["lao", "lao", "ລາວ"] },
    LanguageDef { code: "ne", label: "Nepali", aliases: &["nep", "nepali", "नेपाली"] },
    LanguageDef { code: "si", label: "Sinhala", aliases: &["sin", "sinhala", "සිංහල"] },
    LanguageDef { code: "mr", label: "Marathi", aliases: &["mar", "marathi", "मराठी"] },
    LanguageDef { code: "gu", label: "Gujarati", aliases: &["guj", "gujarati", "ગુજરાતી"] },
    LanguageDef { code: "kn", label: "Kannada", aliases: &["kan", "kannada", "ಕನ್ನಡ"] },
    LanguageDef { code: "ml", label: "Malayalam", aliases: &["mal", "malayalam", "മലയാളം"] },
    LanguageDef { code: "pa", label: "Punjabi", aliases: &["pan", "punjabi", "ਪੰਜਾਬੀ"] },
    LanguageDef { code: "cy", label: "Welsh", aliases: &["cym", "wel", "welsh", "cymraeg"] },
    LanguageDef { code: "ga", label: "Irish", aliases: &["gle", "irish", "gaeilge"] },
];

/// ISO 639-1 codes accepted as bare two-letter language tokens, including the
/// legacy codes still found in subtitle names (`iw`, `in`, `ji`).
const ISO_639_1: &str = "\
    aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch \
    co cr cs cu cv cy da de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga \
    gd gl gn gu gv ha he hi ho hr ht hu hy hz ia id ie ig ii ik io is it iu ja \
    jv ka kg ki kj kk kl km kn ko kr ks ku kv kw ky la lb lg li ln lo lt lu lv \
    mg mh mi mk ml mn mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj om or \
    os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg si sk sl sm sn so sq sr \
    ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi \
    vo wa wo xh yi yo za zh zu iw in ji";

/// Region codes commonly paired with a language in subtitle names. Used to
/// combine `pt` + `br` into `pt-br` even though `br` is also Breton's code.
const COMMON_REGIONS: &str = "\
    us gb uk au ca br pt es mx ar cl co pe ve fr be ch de at it nl se no dk fi \
    pl ru ua tr gr il sa ae eg za ng ke in pk bd lk cn tw hk mo jp kr th vn id \
    my ph sg nz ie is";

/// Flags a subtitle name or directory can carry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FolderFlags {
    forced: bool,
    hearing_impaired: bool,
}

impl FolderFlags {
    fn merge(self, other: Self) -> Self {
        Self {
            forced: self.forced || other.forced,
            hearing_impaired: self.hearing_impaired || other.hearing_impaired,
        }
    }

    fn count(self) -> usize {
        usize::from(self.forced) + usize::from(self.hearing_impaired)
    }
}

/// One discovered sidecar subtitle.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SubtitleTrack {
    /// Location of the sidecar `.srt` file on disk.
    pub path: PathBuf,
    /// Canonical lower-case language tag (`en`, `pt-br`, …), when the name or
    /// a folder states one.
    pub language: Option<String>,
    /// Display label for a player's subtitle menu.
    pub label: String,
    /// A forced-only track (foreign dialogue/signs).
    pub forced: bool,
    /// SDH/CC track.
    pub hearing_impaired: bool,
}

#[derive(Debug, Clone)]
struct CatalogFile {
    path: PathBuf,
    stem: String,
    stem_key: String,
    folder_language: Option<String>,
    folder_flags: FolderFlags,
    /// 0 = beside the media; 1+ = inside a subtitle folder.
    depth: usize,
}

/// Index of the `.srt` files reachable from one media directory, reusable for
/// every media file in that directory.
#[derive(Debug, Clone, Default)]
pub struct DirectorySubtitles {
    files: Vec<CatalogFile>,
}

impl DirectorySubtitles {
    /// Read the media directory and its subtitle subfolders once.
    pub async fn load(directory: &Path) -> Self {
        let mut files = Vec::new();
        let mut pending: VecDeque<(PathBuf, usize, Option<String>, FolderFlags)> = VecDeque::new();
        pending.push_back((directory.to_path_buf(), 0, None, FolderFlags::default()));
        let mut visited_directories = HashSet::new();
        if let Ok(canonical) = tokio::fs::canonicalize(directory).await {
            visited_directories.insert(canonical);
        }
        let mut inspected = 0usize;

        while let Some((current, depth, language, flags)) = pending.pop_front() {
            if inspected >= MAX_SCAN_ENTRIES {
                break;
            }
            let mut entries = match tokio::fs::read_dir(&current).await {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            loop {
                if inspected >= MAX_SCAN_ENTRIES {
                    break;
                }
                let entry = match entries.next_entry().await {
                    Ok(Some(entry)) => entry,
                    _ => break,
                };
                inspected += 1;
                let name = entry.file_name().to_string_lossy().into_owned();
                let file_type = match entry.file_type().await {
                    Ok(file_type) => file_type,
                    Err(_) => continue,
                };
                let path = entry.path();
                // Resolve symlinks just enough to know whether they point at a
                // file or a directory. Symlink directory loops are stopped by
                // the canonical-path visited set below.
                let target_metadata = if file_type.is_symlink() {
                    tokio::fs::metadata(&path).await.ok()
                } else {
                    None
                };
                let is_directory =
                    file_type.is_dir() || target_metadata.as_ref().is_some_and(|m| m.is_dir());
                if is_directory {
                    // Hidden directories are system or trash folders, never a
                    // subtitle folder; a symlinked directory is still followed
                    // when its name qualifies.
                    if name.starts_with('.') || depth >= MAX_SUBTITLE_DEPTH {
                        continue;
                    }
                    let parsed = parse_directory_labels(&name);
                    if depth == 0 {
                        let subtitle_folder = is_subtitle_directory_name(&name);
                        if !subtitle_folder && parsed.language.is_none() {
                            continue;
                        }
                    }
                    if let Ok(canonical) = tokio::fs::canonicalize(&path).await {
                        if !visited_directories.insert(canonical) {
                            continue;
                        }
                    }
                    pending.push_back((
                        path,
                        depth + 1,
                        parsed.language.or(language.clone()),
                        flags.merge(parsed.flags),
                    ));
                    continue;
                }
                // macOS AppleDouble `._*` files are metadata, not subtitles.
                if name.starts_with("._") {
                    continue;
                }
                if !is_srt_file_name(&name) {
                    continue;
                }
                let has_content = match target_metadata {
                    Some(metadata) => metadata.is_file() && metadata.len() > 0,
                    None if file_type.is_file() => entry
                        .metadata()
                        .await
                        .is_ok_and(|metadata| metadata.len() > 0),
                    None => false,
                };
                if !has_content {
                    continue;
                }
                let Some(stem) = Path::new(&name).file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                files.push(CatalogFile {
                    path,
                    stem: stem.to_owned(),
                    stem_key: fold_name(stem),
                    folder_language: language.clone(),
                    folder_flags: flags,
                    depth,
                });
            }
        }
        Self { files }
    }

    fn media_names(media_path: &Path) -> Option<(&str, String, &str, String)> {
        let filename = media_path.file_name().and_then(|name| name.to_str())?;
        let stem = Path::new(filename).file_stem().and_then(|stem| stem.to_str())?;
        Some((
            stem,
            fold_name(stem),
            filename,
            fold_name(filename),
        ))
    }

    /// All sidecars matching `media_path`, best first.
    pub fn tracks_for(&self, media_path: &Path) -> Vec<SubtitleTrack> {
        let Some((stem, stem_key, filename, filename_key)) = Self::media_names(media_path) else {
            return Vec::new();
        };

        let mut scored = Vec::new();
        for file in &self.files {
            // Prefer matching the media stem (`Movie.en.srt`) and also accept
            // names that keep the media extension (`Movie.mkv.en.srt`).
            let target = match_candidate(
                &file.stem,
                &file.stem_key,
                stem,
                &stem_key,
                filename,
                &filename_key,
            );
            let Some((parsed, exact_stem, raw_exact)) = target else {
                continue;
            };
            let language = parsed.language.or_else(|| file.folder_language.clone());
            let flags = FolderFlags {
                forced: parsed.flags.forced || file.folder_flags.forced,
                hearing_impaired: parsed.flags.hearing_impaired || file.folder_flags.hearing_impaired,
            };
            let track = SubtitleTrack {
                path: file.path.clone(),
                language: language.clone(),
                label: make_label(language.as_deref(), flags),
                forced: flags.forced,
                hearing_impaired: flags.hearing_impaired,
            };
            let language_rank = match language.as_deref() {
                None => 0u8,
                Some("en") => 1,
                Some(_) => 2,
            };
            scored.push((
                (
                    track.forced,
                    file.depth,
                    !exact_stem,
                    language_rank,
                    language.unwrap_or_default(),
                    flags.count(),
                    track.hearing_impaired,
                    !raw_exact,
                    file.path.clone(),
                ),
                track,
            ));
        }
        scored.sort_by(|left, right| left.0.cmp(&right.0));
        scored.into_iter().map(|(_, track)| track).collect()
    }

    /// Whether any sidecar matches this media file.
    pub fn has_subtitles(&self, media_path: &Path) -> bool {
        let Some((stem, stem_key, filename, filename_key)) = Self::media_names(media_path) else {
            return false;
        };
        self.files.iter().any(|file| {
            match_candidate(
                &file.stem,
                &file.stem_key,
                stem,
                &stem_key,
                filename,
                &filename_key,
            )
            .is_some()
        })
    }
}

/// All sidecar subtitles for `media_path`, best first.
pub async fn discover_subtitles(media_path: &Path) -> Vec<SubtitleTrack> {
    let Some(directory) = media_path.parent() else {
        return Vec::new();
    };
    DirectorySubtitles::load(directory).await.tracks_for(media_path)
}

/// The preferred sidecar subtitle for `media_path`, if any.
pub async fn preferred_subtitle(media_path: &Path) -> Option<SubtitleTrack> {
    discover_subtitles(media_path).await.into_iter().next()
}

/// Select a track by explicit index or language tag, defaulting to the best
/// match when neither is given. A language request matches the full tag or its
/// primary subtag (`en` matches `en-us`).
pub fn select_subtitle<'a>(
    tracks: &'a [SubtitleTrack],
    track_index: Option<usize>,
    language: Option<&str>,
) -> Option<&'a SubtitleTrack> {
    if let Some(index) = track_index {
        return tracks.get(index);
    }
    if let Some(requested) = language {
        let requested = fold_name(requested);
        return tracks
            .iter()
            .find(|track| track.language.as_deref().is_some_and(|code| code == requested))
            .or_else(|| {
                tracks.iter().find(|track| {
                    track.language.as_deref().is_some_and(|code| {
                        code.split_once('-')
                            .is_some_and(|(primary, _)| primary == requested)
                    })
                })
            });
    }
    tracks.first()
}

/// Whether a path is a `.srt` sidecar (case-insensitive extension).
pub fn is_subtitle_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("srt"))
}

/// Media directories whose subtitle flags may change when `path` changes.
///
/// For an `.srt` this is its own directory plus the media directory above any
/// subtitle/language folder it sits in. For a directory event it walks the
/// directory and its ancestors, so creating, deleting or renaming `Subs/` or
/// `Subs/English/` refreshes the media beside it. The search is bounded by
/// [`MAX_SUBTITLE_DEPTH`].
pub fn media_directories_for_subtitle_path(path: &Path, is_directory: bool) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |directory: PathBuf| {
        if seen.insert(directory.clone()) {
            directories.push(directory);
        }
    };

    if is_directory {
        let mut current = Some(path);
        for _ in 0..=MAX_SUBTITLE_DEPTH {
            let Some(dir) = current else { break };
            let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
                break;
            };
            let relevant = is_subtitle_directory_name(name)
                || parse_directory_labels(name).language.is_some();
            if relevant {
                if let Some(parent) = dir.parent() {
                    add(parent.to_path_buf());
                }
            }
            current = dir.parent();
        }
    } else if is_subtitle_path(path) {
        let Some(parent) = path.parent() else {
            return directories;
        };
        add(parent.to_path_buf());
        let mut current = Some(parent);
        for _ in 0..=MAX_SUBTITLE_DEPTH {
            let Some(dir) = current else { break };
            let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
                break;
            };
            if is_subtitle_directory_name(name) || parse_directory_labels(name).language.is_some()
            {
                if let Some(grandparent) = dir.parent() {
                    add(grandparent.to_path_buf());
                }
            }
            current = dir.parent();
        }
    }
    directories
}

/// Whether `name` is a conventional subtitle folder name in any common
/// language.
fn is_subtitle_directory_name(name: &str) -> bool {
    let lower = fold_name(name);
    if matches!(
        lower.as_str(),
        "subs"
            | "sub"
            | "subtitle"
            | "subtitles"
            | "subtitle files"
            | "subtitles files"
            | "srt"
            | "captions"
            | "caption"
            | "closed captions"
            | "closed captioning"
            | "sous-titres"
            | "sous titres"
            | "untertitel"
            | "subtitulos"
            | "subtítulos"
            | "subtitulo"
            | "subtítulo"
            | "legendas"
            | "legenda"
            | "napisy"
            | "napis"
            | "titulky"
            | "feliratok"
            | "felirat"
            | "subtitrare"
            | "ondertitels"
            | "ondertiteling"
            | "undertekster"
            | "tekstitykset"
            | "podnapisi"
    ) {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|token| matches!(token, "subs" | "subtitles" | "subtitle" | "srt" | "captions" | "caption" | "cc"))
}

fn is_srt_file_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("srt"))
}

fn fold_name(value: &str) -> String {
    crate::text::to_nfc(value).to_lowercase()
}

fn is_iso_639_1(token: &str) -> bool {
    token.len() == 2
        && token.bytes().all(|byte| byte.is_ascii_lowercase())
        && ISO_639_1.split_whitespace().any(|code| code == token)
}

fn is_common_region(token: &str) -> bool {
    token.len() == 2
        && token.bytes().all(|byte| byte.is_ascii_lowercase())
        && COMMON_REGIONS.split_whitespace().any(|code| code == token)
}

fn resolve_language_token(token: &str) -> Option<String> {
    if let Some(def) = LANGUAGES.iter().find(|def| def.code == token) {
        return Some(def.code.to_owned());
    }
    if let Some(def) = LANGUAGES.iter().find(|def| def.aliases.contains(&token)) {
        return Some(def.code.to_owned());
    }
    if is_iso_639_1(token) {
        return Some(token.to_owned());
    }
    None
}

fn language_label(code: &str) -> String {
    if let Some(def) = LANGUAGES.iter().find(|def| def.code == code) {
        return def.label.to_owned();
    }
    if let Some((base, subtag)) = code.split_once('-') {
        let base_label = LANGUAGES
            .iter()
            .find(|def| def.code == base)
            .map(|def| def.label.to_owned())
            .unwrap_or_else(|| base.to_uppercase());
        return format!("{base_label} ({})", subtag.to_uppercase());
    }
    code.to_uppercase()
}

fn make_label(language: Option<&str>, flags: FolderFlags) -> String {
    let mut label = language
        .map(language_label)
        .unwrap_or_else(|| "Subtitles".to_owned());
    if flags.forced {
        label.push_str(" (Forced)");
    }
    if flags.hearing_impaired {
        label.push_str(" (SDH)");
    }
    label
}

fn is_flag_token(token: &str) -> bool {
    matches!(
        token,
        "forced"
            | "forcedonly"
            | "sdh"
            | "cc"
            | "default"
            | "foreign"
            | "signs"
            | "songs"
            | "commentary"
            | "full"
            | "complete"
            | "only"
    )
}

fn is_neutral_token(token: &str) -> bool {
    matches!(
        token,
        "sub" | "subs" | "subtitle" | "subtitles" | "srt" | "caption" | "captions" | "track"
    )
}

#[derive(Debug, Clone, Default)]
struct ParsedLabels {
    language: Option<String>,
    flags: FolderFlags,
    tokens_seen: usize,
}

/// Parse the suffix after the media name (`Movie.en.forced.srt` -> `en`,
/// forced) or a directory name. Returns `None` when an unrecognised token is
/// present, so `Movie.trailer.srt` is never mistaken for `Movie.mkv`'s
/// subtitle.
fn parse_labels(text: &str) -> Option<ParsedLabels> {
    let tokens: Vec<&str> = text
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut result = ParsedLabels::default();
    let mut index = 0;
    while index < tokens.len() {
        let raw = tokens[index];
        let lower = fold_name(raw);
        result.tokens_seen += 1;

        if is_neutral_token(&lower) {
            index += 1;
            continue;
        }
        if is_flag_token(&lower) {
            match lower.as_str() {
                "forced" | "forcedonly" => result.flags.forced = true,
                "sdh" | "cc" => result.flags.hearing_impaired = true,
                _ => {}
            }
            index += 1;
            continue;
        }
        // `hi` is Hindi as a sole language token, and hearing-impaired after a
        // language (`Movie.en.hi.srt`).
        if lower == "hi" && result.language.is_some() {
            result.flags.hearing_impaired = true;
            index += 1;
            continue;
        }
        if let Some(language) = resolve_language_token(&lower) {
            if result.language.is_some() {
                return None;
            }
            let mut combined = language;
            if let Some(next_raw) = tokens.get(index + 1) {
                let next_lower = fold_name(next_raw);
                let is_region = next_lower.len() == 2
                    && next_lower.bytes().all(|byte| byte.is_ascii_lowercase())
                    && !is_neutral_token(&next_lower)
                    && !is_flag_token(&next_lower)
                    && (next_raw
                        .chars()
                        .all(|character| !character.is_ascii_lowercase())
                        || is_common_region(&next_lower));
                let is_script = next_lower.len() == 4
                    && next_lower.bytes().all(|byte| byte.is_ascii_lowercase())
                    && !is_neutral_token(&next_lower)
                    && !is_flag_token(&next_lower);
                let is_numeric_region = next_lower.len() == 3
                    && next_lower.bytes().all(|byte| byte.is_ascii_digit());
                if is_region || is_script || is_numeric_region {
                    combined.push('-');
                    combined.push_str(&next_lower);
                    result.tokens_seen += 1;
                    index += 1;
                }
            }
            result.language = Some(combined);
            index += 1;
            continue;
        }
        return None;
    }
    Some(result)
}

fn parse_directory_labels(name: &str) -> ParsedLabels {
    parse_labels(name).unwrap_or_default()
}

/// Match `candidate_stem` against the media stem (and, secondarily, the full
/// media filename for `Movie.mkv.srt`-style names).
fn match_candidate(
    candidate_stem: &str,
    candidate_key: &str,
    media_stem: &str,
    media_stem_key: &str,
    media_filename: &str,
    media_filename_key: &str,
) -> Option<(ParsedLabels, bool, bool)> {
    if let Some(result) = match_against(
        candidate_stem,
        candidate_key,
        media_stem,
        media_stem_key,
    ) {
        return Some(result);
    }
    if media_filename_key != media_stem_key {
        return match_against(
            candidate_stem,
            candidate_key,
            media_filename,
            media_filename_key,
        );
    }
    None
}

fn match_against(
    candidate_stem: &str,
    candidate_key: &str,
    media_name: &str,
    media_key: &str,
) -> Option<(ParsedLabels, bool, bool)> {
    let raw_exact = || {
        crate::text::to_nfc(candidate_stem).as_ref() == crate::text::to_nfc(media_name).as_ref()
    };
    if candidate_key == media_key {
        return Some((ParsedLabels::default(), true, raw_exact()));
    }
    let rest = candidate_key.strip_prefix(media_key)?;
    let first = rest.chars().next()?;
    if first.is_alphanumeric() {
        return None;
    }
    let parsed = parse_labels(rest)?;
    if parsed.tokens_seen == 0 {
        return None;
    }
    Some((parsed, false, raw_exact()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    async fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.expect("create dir");
        }
        tokio::fs::write(path, contents).await.expect("write file");
    }

    #[tokio::test]
    async fn same_folder_names_and_language_suffixes_are_found() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Show S01E02.mkv");
        write(&media, "video").await;
        write(&root.join("Show S01E02.srt"), "1").await;
        write(&root.join("Show S01E02.en.srt"), "2").await;
        write(&root.join("Show S01E02.Spanish.srt"), "3").await;
        write(&root.join("Show S01E02.pt-BR.forced.srt"), "4").await;
        write(&root.join("Show S01E02.eng.sdh.srt"), "5").await;
        write(&root.join("Show S01E02.en-US.srt"), "6").await;
        write(&root.join("Show S01E02.en.forced.srt"), "8").await;
        write(&root.join("Show S01E02.mkv.srt"), "7").await;

        let tracks = discover_subtitles(&media).await;
        let languages: Vec<_> = tracks
            .iter()
            .map(|track| (track.language.as_deref(), track.path.file_name().unwrap().to_str().unwrap()))
            .collect();
        assert!(languages.iter().any(|(lang, name)| *lang == Some("en") && name.starts_with("Show S01E02.en.")));
        assert!(languages.iter().any(|(lang, _)| *lang == Some("es")));
        assert!(languages.iter().any(|(lang, _)| *lang == Some("pt-br")));
        assert!(languages.iter().any(|(lang, _)| *lang == Some("en-us")));
        assert!(tracks.iter().any(|track| track.label == "English (Forced)"));
        assert!(tracks.iter().any(|track| track.label == "English (SDH)"));
        assert!(tracks.iter().any(|track| track.label == "Portuguese (Brazil) (Forced)"));
    }

    #[tokio::test]
    async fn subfolders_and_language_directories_are_searched() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Film.mkv");
        write(&media, "video").await;
        write(&root.join("Subs/Film.srt"), "1").await;
        write(&root.join("Subtitles/English/Film.srt"), "2").await;
        write(&root.join("Subtitles/en/Film.en.srt"), "3").await;
        write(&root.join("SRT/Season 1/Film.eng.srt"), "4").await;
        write(&root.join("Sous-titres/Film.fr.srt"), "5").await;
        write(&root.join("English/Film.es.srt"), "6").await;
        write(&root.join("Captions/Extras/Film.de.srt"), "7").await;

        let tracks = discover_subtitles(&media).await;
        let names: Vec<_> = tracks
            .iter()
            .map(|track| track.path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        for expected in [
            "Subs/Film.srt",
            "Subtitles/English/Film.srt",
            "Subtitles/en/Film.en.srt",
            "SRT/Season 1/Film.eng.srt",
            "Sous-titres/Film.fr.srt",
            "English/Film.es.srt",
            "Captions/Extras/Film.de.srt",
        ] {
            assert!(names.iter().any(|name| name == expected), "missing {expected}: {names:?}");
        }
        let english = tracks
            .iter()
            .find(|track| track.path.ends_with("Subtitles/English/Film.srt"))
            .expect("folder language");
        assert_eq!(english.language.as_deref(), Some("en"));
    }

    #[tokio::test]
    async fn unrelated_names_formats_and_empty_files_are_ignored() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("Movie2.srt"), "1").await;
        write(&root.join("Movie.trailer.srt"), "1").await;
        write(&root.join("Movie.2024.srt"), "1").await;
        write(&root.join("Movie.en.unknown.srt"), "1").await;
        write(&root.join("Movie.vtt"), "1").await;
        write(&root.join("Movie.ass"), "1").await;
        write(&root.join(".Movie.srt"), "1").await;
        write(&root.join("._Movie.srt"), "1").await;
        write(&root.join("Movie.en.srt"), "").await;

        assert!(discover_subtitles(&media).await.is_empty());
    }

    #[tokio::test]
    async fn exact_same_folder_beats_subfolders_and_forced_is_a_fallback() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("Subs/Movie.srt"), "1").await;
        write(&root.join("Movie.en.srt"), "2").await;
        write(&root.join("Movie.forced.srt"), "3").await;

        let tracks = discover_subtitles(&media).await;
        assert_eq!(tracks[0].path, root.join("Movie.en.srt"));
        assert!(!tracks[0].forced);

        write(&root.join("Movie.srt"), "1").await;
        let tracks = discover_subtitles(&media).await;
        assert_eq!(tracks[0].path, root.join("Movie.srt"));
        assert_eq!(tracks[0].label, "Subtitles");
    }

    #[tokio::test]
    async fn unicode_normalization_and_case_insensitive_matching_work() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let nfc = "F\u{fc}\u{df}en";
        let nfd = "Fu\u{308}\u{df}en";
        let media = root.join(format!("{nfc}.mkv"));
        write(&media, "video").await;
        write(&root.join(format!("{nfd}.EN.SRT")), "1").await;

        let tracks = discover_subtitles(&media).await;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].language.as_deref(), Some("en"));
    }

    #[tokio::test]
    async fn select_by_language_matches_primary_subtag_and_index() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("Movie.en.srt"), "1").await;
        write(&root.join("Movie.es.srt"), "2").await;
        write(&root.join("Movie.pt-BR.srt"), "3").await;

        let tracks = discover_subtitles(&media).await;
        assert_eq!(select_subtitle(&tracks, None, Some("es")).unwrap().language.as_deref(), Some("es"));
        assert_eq!(select_subtitle(&tracks, None, Some("pt")).unwrap().language.as_deref(), Some("pt-br"));
        assert!(select_subtitle(&tracks, Some(99), None).is_none());
        assert_eq!(select_subtitle(&tracks, Some(0), None).unwrap().language.as_deref(), Some("en"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_subtitle_folders_are_followed_without_looping() {
        let temp = tempdir().expect("temp");
        let root = temp.path().join("media");
        let external = temp.path().join("external-subs");
        write(&root.join("Movie.mkv"), "video").await;
        write(&external.join("Movie.en.srt"), "1").await;
        tokio::fs::create_dir_all(&root).await.expect("media dir");
        std::os::unix::fs::symlink(&external, root.join("Subs")).expect("symlink Subs");
        // A loop back to the media directory must not spin the scanner.
        std::os::unix::fs::symlink(&root, external.join("Loop")).expect("symlink loop");

        let tracks = discover_subtitles(&root.join("Movie.mkv")).await;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].language.as_deref(), Some("en"));
    }

    #[tokio::test]
    async fn hidden_media_can_match_its_hidden_subtitle() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join(".hidden.mkv");
        write(&media, "video").await;
        write(&root.join(".hidden.srt"), "1").await;
        write(&root.join("._hidden.srt"), "1").await;

        let tracks = discover_subtitles(&media).await;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].path, root.join(".hidden.srt"));
    }

    #[tokio::test]
    async fn affected_directories_cover_same_folder_language_and_subtitle_folders() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media_dir = root.join("Show/Season 1");
        let sub_file = media_dir.join("Subs/English/Show S01E01.en.srt");
        write(&sub_file, "1").await;

        let dirs = media_directories_for_subtitle_path(&sub_file, false);
        assert!(dirs.contains(&media_dir), "media dir {media_dir:?} in {dirs:?}");

        let subs_dir = media_dir.join("Subs");
        let dirs = media_directories_for_subtitle_path(&subs_dir, true);
        assert!(dirs.contains(&media_dir), "media dir {media_dir:?} in {dirs:?}");
    }
}
