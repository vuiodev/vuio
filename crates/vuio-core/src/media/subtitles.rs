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

/// Sidecar subtitle container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubtitleFormat {
    /// SubRip (`.srt`).
    Srt,
    /// Advanced SubStation Alpha (`.ass`).
    Ass,
    /// SubStation Alpha (`.ssa`).
    Ssa,
}

impl SubtitleFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Ass => "ass",
            Self::Ssa => "ssa",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Srt => 0,
            Self::Ass => 1,
            Self::Ssa => 2,
        }
    }
}

/// One discovered sidecar subtitle.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SubtitleTrack {
    /// Location of the sidecar file on disk.
    pub path: PathBuf,
    /// Container format of the sidecar.
    pub format: SubtitleFormat,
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
struct StemToken {
    text: String,
    in_bracket: bool,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
struct ParsedEpisode {
    title_tokens: Vec<String>,
    season: Option<u32>,
    episode: u32,
    all_tokens: Vec<String>,
    after_marker: Vec<String>,
}

#[derive(Debug, Clone)]
struct CatalogFile {
    path: PathBuf,
    format: SubtitleFormat,
    stem: String,
    stem_key: String,
    folder_language: Option<String>,
    folder_flags: FolderFlags,
    /// 0 = beside the media; 1+ = inside a subtitle folder or subfolder.
    depth: usize,
    /// Top-level directory below the media directory this file lives in.
    branch: Option<PathBuf>,
    /// Whether that top-level directory tree contains another media file, so
    /// single-video fallback must not steal its subtitles.
    branch_has_media: bool,
    hidden: bool,
    episode: Option<ParsedEpisode>,
}

/// Index of the `.srt` files reachable from one media directory, reusable for
/// every media file in that directory.
#[derive(Debug, Clone, Default)]
pub struct DirectorySubtitles {
    files: Vec<CatalogFile>,
    root_media_count: usize,
    single_media_name: Option<String>,
    /// The common show title of the directory's media files, when they all
    /// identify the same show. Lets `01.en.srt`-style number-only subtitles
    /// match that show's episode without matching another show in the folder.
    single_show_title: Option<Vec<String>>,
}

struct EntryInfo {
    name: String,
    path: PathBuf,
    is_directory: bool,
    is_media: bool,
    is_subtitle: bool,
}

async fn inspect_entry(entry: tokio::fs::DirEntry) -> Option<EntryInfo> {
    let name = entry.file_name().to_string_lossy().into_owned();
    let file_type = entry.file_type().await.ok()?;
    let path = entry.path();
    let target_metadata = if file_type.is_symlink() {
        tokio::fs::metadata(&path).await.ok()
    } else {
        None
    };
    let is_directory = file_type.is_dir() || target_metadata.as_ref().is_some_and(|m| m.is_dir());
    if is_directory {
        return Some(EntryInfo {
            name,
            path,
            is_directory: true,
            is_media: false,
            is_subtitle: false,
        });
    }
    let has_content = match target_metadata {
        Some(metadata) => metadata.is_file() && metadata.len() > 0,
        None if file_type.is_file() => entry
            .metadata()
            .await
            .is_ok_and(|metadata| metadata.len() > 0),
        None => false,
    };
    let is_subtitle = has_content && subtitle_format_for_name(&name).is_some();
    let is_media = has_content && is_audio_video_file_name(&name);
    Some(EntryInfo {
        name,
        path,
        is_directory: false,
        is_media,
        is_subtitle,
    })
}

fn is_audio_video_file_name(name: &str) -> bool {
    let Some(extension) = Path::new(name).extension().and_then(|value| value.to_str()) else {
        return false;
    };
    let mime = crate::platform::filesystem::get_mime_type_for_extension(extension);
    mime.starts_with("video/") || (mime.starts_with("audio/") && mime != "audio/radio")
}

fn catalog_file(
    entry: &EntryInfo,
    depth: usize,
    language: Option<String>,
    flags: FolderFlags,
    branch: Option<PathBuf>,
) -> Option<CatalogFile> {
    if !entry.is_subtitle {
        return None;
    }
    let format = subtitle_format_for_name(&entry.name)?;
    let stem = Path::new(&entry.name).file_stem()?.to_str()?.to_owned();
    let stem_key = fold_name(&stem);
    let episode = parse_episode(&stem);
    Some(CatalogFile {
        path: entry.path.clone(),
        format,
        stem,
        stem_key,
        folder_language: language,
        folder_flags: flags,
        depth,
        branch,
        branch_has_media: false,
        hidden: entry.name.starts_with('.'),
        episode,
    })
}

impl DirectorySubtitles {
    /// Read the media directory and its subtitle subfolders once.
    pub async fn load(directory: &Path) -> Self {
        let mut files = Vec::new();
        let mut root_media_names = Vec::new();
        let mut root_dirs: Vec<(PathBuf, String)> = Vec::new();
        let mut visited_directories = HashSet::new();
        if let Ok(canonical) = tokio::fs::canonicalize(directory).await {
            visited_directories.insert(canonical);
        }
        let mut inspected = 0usize;

        let mut entries = match tokio::fs::read_dir(directory).await {
            Ok(entries) => entries,
            Err(_) => return Self::default(),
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
            let Some(info) = inspect_entry(entry).await else {
                continue;
            };
            if info.name.starts_with('.') && info.is_directory {
                continue;
            }
            if info.name.starts_with("._") {
                continue;
            }
            if info.is_directory {
                root_dirs.push((info.path, info.name));
                continue;
            }
            if info.is_media {
                root_media_names.push(info.name);
                continue;
            }
            if let Some(file) = catalog_file(
                &info,
                0,
                None,
                FolderFlags::default(),
                None,
            ) {
                files.push(file);
            }
        }

        let root_media_count = root_media_names.len();
        let mut common_title: Option<Vec<String>> = None;
        let mut mixed_titles = false;
        for name in &root_media_names {
            let Some(stem) = Path::new(name).file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let Some(episode) = parse_episode(stem) else {
                continue;
            };
            if episode.title_tokens.is_empty() {
                continue;
            }
            match &common_title {
                Some(existing) if *existing != episode.title_tokens => mixed_titles = true,
                Some(_) => {}
                None => common_title = Some(episode.title_tokens),
            }
        }
        let single_show_title = if mixed_titles { None } else { common_title };
        let single_media_name = if root_media_count == 1 {
            root_media_names.into_iter().next()
        } else {
            None
        };
        let single_media_folder = root_media_count == 1;

        // Only descend into subtitle folders by name in multi-media folders.
        // With one media file in this directory, every subfolder may hold its
        // subtitles (`Subs/`, `English/`, an arbitrary `Extras/` etc).
        let mut pending: VecDeque<(PathBuf, usize, Option<String>, FolderFlags, PathBuf)> =
            VecDeque::new();
        for (path, name) in root_dirs {
            let parsed = parse_directory_labels(&name);
            let subtitle_folder = is_subtitle_directory_name(&name);
            if !subtitle_folder && parsed.language.is_none() && !single_media_folder {
                continue;
            }
            if let Ok(canonical) = tokio::fs::canonicalize(&path).await {
                if !visited_directories.insert(canonical) {
                    continue;
                }
            }
            let branch = path.clone();
            pending.push_back((path, 1, parsed.language, parsed.flags, branch));
        }

        let mut media_branches = HashSet::new();
        while let Some((current, depth, language, flags, branch)) = pending.pop_front() {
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
                let Some(info) = inspect_entry(entry).await else {
                    continue;
                };
                if info.name.starts_with('.') && info.is_directory {
                    continue;
                }
                if info.name.starts_with("._") {
                    continue;
                }
                if info.is_directory {
                    if depth >= MAX_SUBTITLE_DEPTH {
                        continue;
                    }
                    let parsed = parse_directory_labels(&info.name);
                    if let Ok(canonical) = tokio::fs::canonicalize(&info.path).await {
                        if !visited_directories.insert(canonical) {
                            continue;
                        }
                    }
                    pending.push_back((
                        info.path,
                        depth + 1,
                        parsed.language.or(language.clone()),
                        flags.merge(parsed.flags),
                        branch.clone(),
                    ));
                    continue;
                }
                if info.is_media {
                    media_branches.insert(branch.clone());
                    continue;
                }
                if let Some(file) = catalog_file(
                    &info,
                    depth,
                    language.clone(),
                    flags,
                    Some(branch.clone()),
                ) {
                    files.push(file);
                }
            }
        }
        for file in &mut files {
            file.branch_has_media = file
                .branch
                .as_ref()
                .is_some_and(|branch| media_branches.contains(branch));
        }
        Self {
            files,
            root_media_count,
            single_media_name,
            single_show_title,
        }
    }

    /// Whether the media directory itself holds exactly one audio/video file,
    /// which enables linking all subtitles in it (and its subfolders) to that
    /// file. Used by the watcher to know whether an arbitrary ancestor folder
    /// needs its media flags recomputed.
    pub fn has_single_root_media(&self) -> bool {
        self.root_media_count == 1
    }

    fn fallback_active_for(&self, media_path: &Path) -> bool {
        match self.root_media_count {
            0 => true,
            1 => {
                let filename = media_path.file_name().and_then(|name| name.to_str());
                filename.is_some() && self.single_media_name.as_deref() == filename
            }
            _ => false,
        }
    }

    fn media_names(media_path: &Path) -> Option<(&str, String, &str, String)> {
        let filename = media_path.file_name().and_then(|name| name.to_str())?;
        let stem = Path::new(filename).file_stem().and_then(|stem| stem.to_str())?;
        Some((stem, fold_name(stem), filename, fold_name(filename)))
    }

    /// All sidecars matching `media_path`, best first.
    pub fn tracks_for(&self, media_path: &Path) -> Vec<SubtitleTrack> {
        let Some((stem, stem_key, filename, filename_key)) = Self::media_names(media_path) else {
            return Vec::new();
        };
        let media_episode = parse_episode(stem);
        let fallback_active = self.fallback_active_for(media_path);
        let media_hidden = filename.starts_with('.');

        let mut scored = Vec::new();
        for file in &self.files {
            let mut labels: Option<(ParsedLabels, bool, bool, bool, bool)> = None;
            // Prefer matching the media stem (`Movie.en.srt`) and also accept
            // names that keep the media extension (`Movie.mkv.en.srt`).
            if let Some((parsed, exact_stem, raw_exact)) = match_candidate(
                &file.stem,
                &file.stem_key,
                stem,
                &stem_key,
                filename,
                &filename_key,
            ) {
                labels = Some((parsed, exact_stem, raw_exact, true, false));
            } else if let (Some(media_episode), Some(candidate_episode)) =
                (&media_episode, &file.episode)
            {
                if episodes_match(
                    media_episode,
                    candidate_episode,
                    self.single_show_title.as_deref(),
                ) {
                    let parsed = episode_labels(candidate_episode);
                    labels = Some((parsed, false, false, true, false));
                }
            }
            let hidden_fallback = file.hidden && !media_hidden;
            if labels.is_none()
                && fallback_active
                && !file.branch_has_media
                && !hidden_fallback
            {
                // A folder with one video and many subtitle files: every srt
                // beside it (or in one of its subfolders) belongs to that video.
                let parsed = parse_labels_loose(&file.stem);
                let generic = parsed.language.is_none()
                    && !parsed.flags.forced
                    && !parsed.flags.hearing_impaired
                    && file.folder_language.is_none()
                    && !file.folder_flags.forced
                    && !file.folder_flags.hearing_impaired;
                labels = Some((parsed, false, false, false, generic));
            }
            let Some((parsed, exact_stem, raw_exact, matched, generic_fallback)) = labels else {
                continue;
            };
            let language = parsed.language.or_else(|| file.folder_language.clone());
            let flags = FolderFlags {
                forced: parsed.flags.forced || file.folder_flags.forced,
                hearing_impaired: parsed.flags.hearing_impaired
                    || file.folder_flags.hearing_impaired,
            };
            let label = if generic_fallback {
                file.stem.clone()
            } else {
                make_label(language.as_deref(), flags)
            };
            let track = SubtitleTrack {
                path: file.path.clone(),
                format: file.format,
                language: language.clone(),
                label,
                forced: flags.forced,
                hearing_impaired: flags.hearing_impaired,
            };
            let language_rank = match language.as_deref() {
                Some("en") => 0u8,
                Some(_) => 1,
                None => 2,
            };
            scored.push((
                (
                    track.forced,
                    !matched,
                    file.depth,
                    !exact_stem,
                    language_rank,
                    language.unwrap_or_default(),
                    flags.count(),
                    track.hearing_impaired,
                    !raw_exact,
                    file.format.rank(),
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
        let media_episode = parse_episode(stem);
        let fallback_active = self.fallback_active_for(media_path);
        let media_hidden = filename.starts_with('.');
        self.files.iter().any(|file| {
            if match_candidate(
                &file.stem,
                &file.stem_key,
                stem,
                &stem_key,
                filename,
                &filename_key,
            )
            .is_some()
            {
                return true;
            }
            if let (Some(media_episode), Some(candidate_episode)) =
                (&media_episode, &file.episode)
            {
                if episodes_match(
                    media_episode,
                    candidate_episode,
                    self.single_show_title.as_deref(),
                ) {
                    return true;
                }
            }
            fallback_active && !file.branch_has_media && (!file.hidden || media_hidden)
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

/// Whether a path is a supported sidecar subtitle (`.srt`, `.ass` or `.ssa`,
/// case-insensitive extension).
pub fn is_subtitle_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "srt" | "ass" | "ssa"
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffectedMediaDirectory {
    pub path: PathBuf,
    /// True for arbitrary ancestor folders only relevant when they hold a
    /// single media file (fallback linking). Recognised subtitle folders and
    /// the sidecar's own directory are always refreshed.
    pub requires_single_media: bool,
}

/// Media directories whose subtitle flags may change when `path` changes.
///
/// For an `.srt` this is its own directory plus the media directory above any
/// subtitle/language folder it sits in, and candidate ancestors that may hold
/// a single media file whose fallback links subtitles from arbitrary
/// subfolders. For a directory event it walks the directory and its ancestors,
/// so creating, deleting or renaming `Subs/` or `Subs/English/` refreshes the
/// media beside it. The search is bounded by [`MAX_SUBTITLE_DEPTH`].
pub fn media_directories_for_subtitle_path(
    path: &Path,
    is_directory: bool,
) -> Vec<AffectedMediaDirectory> {
    let mut directories = Vec::new();
    let mut add = |directory: PathBuf, requires_single_media: bool| {
        if let Some(existing) = directories
            .iter_mut()
            .find(|entry: &&mut AffectedMediaDirectory| entry.path == directory)
        {
            existing.requires_single_media &= requires_single_media;
        } else {
            directories.push(AffectedMediaDirectory {
                path: directory,
                requires_single_media,
            });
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
            if let Some(parent) = dir.parent() {
                add(parent.to_path_buf(), !relevant);
            }
            current = dir.parent();
        }
    } else if is_subtitle_path(path) {
        let Some(parent) = path.parent() else {
            return directories;
        };
        add(parent.to_path_buf(), false);
        let mut current = Some(parent);
        for _ in 0..=MAX_SUBTITLE_DEPTH {
            let Some(dir) = current else { break };
            let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
                break;
            };
            let relevant = is_subtitle_directory_name(name)
                || parse_directory_labels(name).language.is_some();
            if let Some(grandparent) = dir.parent() {
                add(grandparent.to_path_buf(), !relevant);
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

fn subtitle_format_for_name(name: &str) -> Option<SubtitleFormat> {
    let extension = Path::new(name).extension().and_then(|value| value.to_str())?;
    if extension.eq_ignore_ascii_case("srt") {
        Some(SubtitleFormat::Srt)
    } else if extension.eq_ignore_ascii_case("ass") {
        Some(SubtitleFormat::Ass)
    } else if extension.eq_ignore_ascii_case("ssa") {
        Some(SubtitleFormat::Ssa)
    } else {
        None
    }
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

fn tokenize_stem(value: &str) -> Vec<StemToken> {
    let folded = fold_name(value);
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut start = 0usize;
    let mut bracket_depth = 0usize;
    let flush = |current: &mut String,
                 start: usize,
                 end: usize,
                 bracket_depth: usize,
                 tokens: &mut Vec<StemToken>| {
        if !current.is_empty() {
            tokens.push(StemToken {
                text: std::mem::take(current),
                in_bracket: bracket_depth > 0,
                start,
                end,
            });
        }
    };
    for (offset, character) in folded.char_indices() {
        match character {
            '(' | '[' | '{' => {
                flush(&mut current, start, offset, bracket_depth, &mut tokens);
                bracket_depth += 1;
            }
            ')' | ']' | '}' => {
                flush(&mut current, start, offset, bracket_depth, &mut tokens);
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            value if value.is_alphanumeric() => {
                if current.is_empty() {
                    start = offset;
                }
                current.push(value);
            }
            _ => flush(&mut current, start, offset, bracket_depth, &mut tokens),
        }
    }
    flush(
        &mut current,
        start,
        folded.len(),
        bracket_depth,
        &mut tokens,
    );
    tokens
}

fn char_after_skipping_spaces(text: &str, end: usize) -> Option<char> {
    text.get(end..)?
        .chars()
        .find(|character| !character.is_whitespace())
}

fn char_before_skipping_spaces(text: &str, start: usize) -> Option<char> {
    text.get(..start)?
        .chars()
        .rev()
        .find(|character| !character.is_whitespace())
}

fn is_episode_dash(character: char) -> bool {
    matches!(character, '-' | '–' | '—' | '~')
}

fn parse_number_token(token: &str) -> Option<u32> {
    if token.is_empty() || token.len() > 3 || !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

fn parse_sxe(token: &str) -> Option<(u32, u32)> {
    let rest = token.strip_prefix('s')?;
    let (season, episode_part) = rest.split_once('e')?;
    if season.is_empty()
        || season.len() > 3
        || !season.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let episode_digits: String = episode_part
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if episode_digits.is_empty() || episode_digits.len() > 3 {
        return None;
    }
    Some((season.parse().ok()?, episode_digits.parse().ok()?))
}

fn parse_nx(token: &str) -> Option<(u32, u32)> {
    let (season, episode) = token.split_once('x')?;
    if season.is_empty()
        || season.len() > 2
        || !season.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let episode_digits: String = episode
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if episode_digits.is_empty() || episode_digits.len() > 3 {
        return None;
    }
    Some((season.parse().ok()?, episode_digits.parse().ok()?))
}

fn parse_e(token: &str) -> Option<u32> {
    let digits = token.strip_prefix('e')?;
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn parse_standalone_episode(token: &str) -> Option<u32> {
    if let Some(number) = parse_number_token(token) {
        return Some(number);
    }
    let digits: String = token
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    let rest = token.strip_prefix(&digits)?;
    let version = rest.strip_prefix('v')?;
    if !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit()) {
        digits.parse().ok()
    } else {
        None
    }
}

fn is_release_token(token: &str) -> bool {
    matches!(
        token,
        "1080p"
            | "720p"
            | "2160p"
            | "480p"
            | "576p"
            | "4k"
            | "uhd"
            | "bluray"
            | "blurayrip"
            | "bdrip"
            | "brrip"
            | "web"
            | "webdl"
            | "webrip"
            | "hdtv"
            | "dvdrip"
            | "remux"
            | "x264"
            | "x265"
            | "h264"
            | "h265"
            | "hevc"
            | "avc"
            | "aac"
            | "ac3"
            | "eac3"
            | "dts"
            | "flac"
            | "10bit"
            | "8bit"
            | "hdr"
            | "sdr"
            | "proper"
            | "repack"
            | "extended"
            | "unrated"
            | "imax"
            | "internal"
            | "dual"
            | "multi"
            | "subbed"
            | "dubbed"
    )
}

/// Extract a season/episode identity and the title tokens before it from a
/// release filename. Covers `S01E02`, `1x02`, `Season 1 Episode 2`, `E02` and
/// the anime `Title - 01` / `Title 01` numbering.
fn parse_episode(stem: &str) -> Option<ParsedEpisode> {
    let tokens = tokenize_stem(stem);
    if tokens.is_empty() {
        return None;
    }
    // (marker token index, title end index, season, episode)
    let mut marker: Option<(usize, usize, Option<u32>, u32)> = None;
    for (index, token) in tokens.iter().enumerate() {
        if let Some((season, episode)) = parse_sxe(&token.text) {
            marker = Some((index, index, Some(season), episode));
            break;
        }
        if let Some((season, episode)) = parse_nx(&token.text) {
            marker = Some((index, index, Some(season), episode));
            break;
        }
        if let Some(episode) = parse_e(&token.text) {
            marker = Some((index, index, None, episode));
            break;
        }
    }
    if marker.is_none() {
        for index in 0..tokens.len() {
            let text = tokens[index].text.as_str();
            if matches!(text, "season" | "series")
                && index + 3 < tokens.len()
                && matches!(tokens[index + 2].text.as_str(), "episode" | "ep" | "e")
            {
                if let (Some(season), Some(episode)) = (
                    parse_number_token(&tokens[index + 1].text),
                    parse_number_token(&tokens[index + 3].text),
                ) {
                    marker = Some((index + 3, index, Some(season), episode));
                    break;
                }
            }
            if matches!(text, "episode" | "ep" | "e") && index + 1 < tokens.len() {
                if let Some(episode) = parse_number_token(&tokens[index + 1].text) {
                    marker = Some((index + 1, index, None, episode));
                    break;
                }
            }
        }
    }
    if marker.is_none() {
        // Anime and plain numbered episodes. Prefer a number introduced by a
        // dash (`Anime Title 2 - 01` -> 01, `Show - 01 - 24 Hours` -> 01),
        // then a number at a name boundary, then the last short number.
        let folded = fold_name(stem);
        let candidates: Vec<(usize, Option<u32>, u32, bool, bool)> = tokens
            .iter()
            .enumerate()
            .filter_map(|(index, token)| {
                let episode = parse_standalone_episode(&token.text)?;
                let preceded_by_dash = char_before_skipping_spaces(&folded, token.start)
                    .is_some_and(is_episode_dash);
                let at_boundary = char_after_skipping_spaces(&folded, token.end)
                    .is_none_or(|character| !character.is_alphanumeric());
                Some((index, None, episode, preceded_by_dash, at_boundary))
            })
            .collect();
        marker = candidates
            .iter()
            .find(|candidate| candidate.3)
            .map(|&(index, season, episode, _, _)| (index, index, season, episode))
            .or_else(|| {
                candidates
                    .iter()
                    .rev()
                    .find(|candidate| candidate.4)
                    .map(|&(index, season, episode, _, _)| (index, index, season, episode))
            })
            .or_else(|| {
                candidates
                    .last()
                    .map(|&(index, season, episode, _, _)| (index, index, season, episode))
            });
    }
    let (marker_index, title_end, season, episode) = marker?;
    let mut title_tokens: Vec<String> = tokens[..title_end]
        .iter()
        .filter(|token| !token.in_bracket)
        .map(|token| token.text.clone())
        .filter(|token| {
            !is_release_token(token)
                && !matches!(token.as_str(), "season" | "series" | "episode" | "ep")
        })
        .collect();
    while title_tokens.last().is_some_and(|token| {
        token.len() == 4 && token.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        title_tokens.pop();
    }
    let all_tokens = tokens.iter().map(|token| token.text.clone()).collect();
    let after_marker = tokens[marker_index + 1..]
        .iter()
        .map(|token| token.text.clone())
        .collect();
    Some(ParsedEpisode {
        title_tokens,
        season,
        episode,
        all_tokens,
        after_marker,
    })
}

fn episodes_match(
    media: &ParsedEpisode,
    candidate: &ParsedEpisode,
    single_show_title: Option<&[String]>,
) -> bool {
    if media.episode != candidate.episode {
        return false;
    }
    match (media.season, candidate.season) {
        (Some(left), Some(right)) if left != right => return false,
        (Some(season), None) | (None, Some(season)) if season > 1 => return false,
        _ => {}
    }
    if media.title_tokens.is_empty() && candidate.title_tokens.is_empty() {
        return true;
    }
    if candidate.title_tokens.is_empty() {
        return media
            .title_tokens
            .iter()
            .map(String::as_str)
            .eq(single_show_title.unwrap_or_default().iter().map(String::as_str))
            && !media.title_tokens.is_empty();
    }
    if media.title_tokens.is_empty() {
        return false;
    }
    media.title_tokens == candidate.title_tokens
}

fn parse_labels_loose_tokens(tokens: &[String]) -> ParsedLabels {
    let mut result = ParsedLabels::default();
    let mut index = 0usize;
    while index < tokens.len() {
        let lower = tokens[index].as_str();
        result.tokens_seen += 1;
        if is_neutral_token(lower) {
            index += 1;
            continue;
        }
        if is_flag_token(lower) {
            match lower {
                "forced" | "forcedonly" => result.flags.forced = true,
                "sdh" | "cc" => result.flags.hearing_impaired = true,
                _ => {}
            }
            index += 1;
            continue;
        }
        if lower == "hi" && result.language.is_some() {
            result.flags.hearing_impaired = true;
            index += 1;
            continue;
        }
        if let Some(language) = resolve_language_token(lower) {
            if result.language.is_none() {
                let mut combined = language;
                if let Some(next) = tokens.get(index + 1) {
                    let is_region = next.len() == 2
                        && next.bytes().all(|byte| byte.is_ascii_lowercase())
                        && !is_neutral_token(next)
                        && !is_flag_token(next)
                        && is_common_region(next);
                    let is_script = next.len() == 4
                        && next.bytes().all(|byte| byte.is_ascii_lowercase())
                        && !is_neutral_token(next)
                        && !is_flag_token(next);
                    let is_numeric_region = next.len() == 3
                        && next.bytes().all(|byte| byte.is_ascii_digit());
                    if is_region || is_script || is_numeric_region {
                        combined.push('-');
                        combined.push_str(next);
                        result.tokens_seen += 1;
                        index += 1;
                    }
                }
                result.language = Some(combined);
            }
            index += 1;
            continue;
        }
        index += 1;
    }
    result
}

fn parse_labels_loose(text: &str) -> ParsedLabels {
    let tokens: Vec<String> = tokenize_stem(text)
        .into_iter()
        .map(|token| token.text)
        .collect();
    parse_labels_loose_tokens(&tokens)
}

fn episode_labels(candidate: &ParsedEpisode) -> ParsedLabels {
    let mut labels = parse_labels_loose_tokens(&candidate.after_marker);
    if labels.language.is_none() {
        let leftovers: Vec<String> = candidate
            .all_tokens
            .iter()
            .filter(|token| !candidate.title_tokens.contains(token))
            .cloned()
            .collect();
        let extra = parse_labels_loose_tokens(&leftovers);
        labels.language = extra.language;
        labels.flags = labels.flags.merge(extra.flags);
    }
    labels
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
    async fn unrelated_names_formats_and_empty_files_are_ignored_in_multi_media_folder() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        // A second video turns off single-video fallback, so unrelated names
        // cannot be linked just because they share the folder.
        write(&root.join("Other.mkv"), "video").await;
        write(&root.join("Movie2.srt"), "1").await;
        write(&root.join("Movie.trailer.srt"), "1").await;
        write(&root.join("Movie.2024.srt"), "1").await;
        write(&root.join("Movie.en.unknown.srt"), "1").await;
        write(&root.join("Movie.vtt"), "1").await;
        write(&root.join("Movie.sub"), "1").await;
        write(&root.join(".Movie.srt"), "1").await;
        write(&root.join("._Movie.srt"), "1").await;
        write(&root.join("Movie.en.srt"), "").await;

        assert!(discover_subtitles(&media).await.is_empty());
    }

    #[tokio::test]
    async fn ass_and_ssa_sidecars_are_discovered_with_their_format() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("Movie.srt"), "1").await;
        write(&root.join("Movie.ass"), "2").await;
        write(&root.join("Movie.en.ass"), "3").await;
        write(&root.join("Movie.en.ssa"), "4").await;
        write(&root.join("Subs/Movie.es.SSA"), "5").await;
        // A second video disables single-media fallback, so only named
        // matches count.
        write(&root.join("Other.mkv"), "video").await;

        let tracks = discover_subtitles(&media).await;
        let find = |name: &str| {
            tracks
                .iter()
                .find(|track| track.path.file_name().and_then(|n| n.to_str()) == Some(name))
                .unwrap_or_else(|| panic!("missing {name}: {tracks:?}"))
        };
        assert_eq!(find("Movie.srt").format, SubtitleFormat::Srt);
        assert_eq!(find("Movie.ass").format, SubtitleFormat::Ass);
        assert_eq!(find("Movie.en.ass").format, SubtitleFormat::Ass);
        assert_eq!(find("Movie.en.ssa").format, SubtitleFormat::Ssa);
        assert_eq!(find("Movie.es.SSA").format, SubtitleFormat::Ssa);
        assert_eq!(find("Movie.en.ssa").language.as_deref(), Some("en"));
        assert_eq!(find("Movie.es.SSA").language.as_deref(), Some("es"));
        // SRT wins the default when both are otherwise equivalent.
        assert_eq!(tracks[0].format, SubtitleFormat::Srt);
    }

    #[tokio::test]
    async fn single_media_folder_links_all_sidecars_and_subfolders() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("English.srt"), "1").await;
        write(&root.join("Spanish.srt"), "2").await;
        write(&root.join("SomeReleaseGroup.srt"), "3").await;
        write(&root.join("Forced.srt"), "4").await;
        write(&root.join("Random Subs/Deutsch.srt"), "5").await;
        write(&root.join("Subtitles/English/Film.srt"), "6").await;
        // A subtitle belonging to another media tree in a subfolder must not
        // be stolen by the root media file.
        write(&root.join("Extras/Other.mkv"), "video").await;
        write(&root.join("Extras/Other.srt"), "7").await;
        write(&root.join("Extras/English.srt"), "8").await;

        let tracks = discover_subtitles(&media).await;
        let names: Vec<_> = tracks
            .iter()
            .map(|track| {
                track
                    .path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        for expected in [
            "English.srt",
            "Spanish.srt",
            "SomeReleaseGroup.srt",
            "Forced.srt",
            "Random Subs/Deutsch.srt",
            "Subtitles/English/Film.srt",
        ] {
            assert!(names.iter().any(|name| name == expected), "missing {expected}: {names:?}");
        }
        assert!(!names.iter().any(|name| name.starts_with("Extras/")));
        let english = tracks
            .iter()
            .find(|track| track.path == root.join("English.srt"))
            .expect("English fallback");
        assert_eq!(english.language.as_deref(), Some("en"));
        assert_eq!(english.label, "English");
        let release = tracks
            .iter()
            .find(|track| track.path == root.join("SomeReleaseGroup.srt"))
            .expect("generic fallback");
        assert_eq!(release.language, None);
        assert_eq!(release.label, "SomeReleaseGroup");
        // Preferred track is the language-labelled English sidecar.
        assert_eq!(tracks[0].path, root.join("English.srt"));
    }

    #[tokio::test]
    async fn single_media_explicit_name_wins_over_generic_sidecars() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let media = root.join("Movie.mkv");
        write(&media, "video").await;
        write(&root.join("Movie.en.srt"), "1").await;
        write(&root.join("English.srt"), "2").await;
        write(&root.join("Spanish.srt"), "3").await;

        let tracks = discover_subtitles(&media).await;
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].path, root.join("Movie.en.srt"));
    }

    #[tokio::test]
    async fn multi_media_folder_does_not_link_generic_subtitles() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let first = root.join("Episode 1.mkv");
        let second = root.join("Episode 2.mkv");
        write(&first, "video").await;
        write(&second, "video").await;
        write(&root.join("English.srt"), "1").await;
        write(&root.join("Episode 1.en.srt"), "2").await;
        write(&root.join("Episode 2.es.srt"), "3").await;

        let first_tracks = discover_subtitles(&first).await;
        assert_eq!(first_tracks.len(), 1);
        assert_eq!(first_tracks[0].path, root.join("Episode 1.en.srt"));
        let second_tracks = discover_subtitles(&second).await;
        assert_eq!(second_tracks.len(), 1);
        assert_eq!(second_tracks[0].path, root.join("Episode 2.es.srt"));
    }

    #[tokio::test]
    async fn tv_release_names_match_by_episode_identity() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let one = root.join("Show.S01E01.1080p.WEB-DL.x264-Group.mkv");
        let two = root.join("Show.S01E02.720p.HDTV.x264-Other.mkv");
        let two_season = root.join("Show.S02E01.1080p.WEB-DL.mkv");
        write(&one, "video").await;
        write(&two, "video").await;
        write(&two_season, "video").await;
        write(&root.join("Show.S01E01.en.srt"), "1").await;
        write(&root.join("Show.S01E01.es.srt"), "2").await;
        write(&root.join("Show S01E01 [English].srt"), "3").await;
        write(&root.join("Show.S01E02.en.srt"), "4").await;
        write(&root.join("Show - 01.fr.srt"), "5").await;
        write(&root.join("Show.S02E01.en.srt"), "6").await;
        write(&root.join("01.en.srt"), "7").await;
        write(&root.join("02.es.srt"), "8").await;

        let one_tracks = discover_subtitles(&one).await;
        let one_names: Vec<_> = one_tracks
            .iter()
            .map(|track| track.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(one_names.contains(&"Show.S01E01.en.srt".to_string()), "{one_names:?}");
        assert!(one_names.contains(&"Show.S01E01.es.srt".to_string()), "{one_names:?}");
        assert!(one_names.contains(&"Show S01E01 [English].srt".to_string()), "{one_names:?}");
        assert!(one_names.contains(&"Show - 01.fr.srt".to_string()), "{one_names:?}");
        assert!(one_names.contains(&"01.en.srt".to_string()), "{one_names:?}");
        assert!(!one_names.iter().any(|name| name.contains("S01E02") || name.contains("S02E01") || name == "02.es.srt"));

        let two_tracks = discover_subtitles(&two).await;
        let two_names: Vec<_> = two_tracks
            .iter()
            .map(|track| track.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(two_names.contains(&"Show.S01E02.en.srt".to_string()), "{two_names:?}");
        assert!(two_names.contains(&"02.es.srt".to_string()), "{two_names:?}");
        assert!(!two_names.iter().any(|name| name == "01.en.srt"));

        let two_season_tracks = discover_subtitles(&two_season).await;
        let season_names: Vec<_> = two_season_tracks
            .iter()
            .map(|track| track.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(season_names, vec!["Show.S02E01.en.srt".to_string()]);
    }

    #[tokio::test]
    async fn anime_batch_episode_matching_ignores_group_tags_and_release_differences() {
        let temp = tempdir().expect("temp");
        let root = temp.path();
        let one = root.join("[SubsPlease] Anime Title - 01 (1080p) [ABCD1234].mkv");
        let two = root.join("[SubsPlease] Anime Title - 02 (1080p) [EFGH5678].mkv");
        write(&one, "video").await;
        write(&two, "video").await;
        write(&root.join("[OtherGroup] Anime Title - 01 (English).srt"), "1").await;
        write(&root.join("[SubsPlease] Anime Title - 01 [Spanish].srt"), "2").await;
        write(&root.join("Anime Title - 02.en.srt"), "3").await;

        let one_tracks = discover_subtitles(&one).await;
        let names: Vec<_> = one_tracks
            .iter()
            .map(|track| track.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().any(|name| name.contains("- 01")));
        assert!(!names.iter().any(|name| name.contains("- 02")));
        assert!(one_tracks.iter().any(|track| track.label == "English"));
        assert!(one_tracks.iter().any(|track| track.label == "Spanish"));

        let two_tracks = discover_subtitles(&two).await;
        assert_eq!(two_tracks.len(), 1);
        assert_eq!(two_tracks[0].language.as_deref(), Some("en"));
        assert!(two_tracks[0].path.ends_with("Anime Title - 02.en.srt"));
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
        assert!(
            dirs.iter().any(|entry| entry.path == media_dir),
            "media dir {media_dir:?} in {dirs:?}"
        );

        let subs_dir = media_dir.join("Subs");
        let dirs = media_directories_for_subtitle_path(&subs_dir, true);
        assert!(
            dirs.iter().any(|entry| entry.path == media_dir),
            "media dir {media_dir:?} in {dirs:?}"
        );
    }
}
