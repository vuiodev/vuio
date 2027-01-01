//! Subtitle text conversion: SubRip (`.srt`), SubStation Alpha (`.ass`/`.ssa`) and
//! WebVTT.
//!
//! Sidecar subtitles are stored as SRT or ASS/SSA, while televisions expect SRT and the
//! HTML `<track>` element accepts WebVTT only. SRT to WebVTT is a small timing transform;
//! ASS/SSA dialogue is reduced to plain text cues with style overrides stripped and then
//! fed through the same SRT/WebVTT writers.

use std::fmt::Write as _;

/// Decode subtitle bytes as text, handling UTF-8 (lossily) and UTF-16 BOMs commonly
/// written by subtitle editors.
pub fn decode_subtitle_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16(bytes.get(2..).unwrap_or_default(), true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16(bytes.get(2..).unwrap_or_default(), false);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    char::decode_utf16(units)
        .map(|result| result.unwrap_or('\u{fffd}'))
        .collect()
}

/// Convert SubRip text into WebVTT.
///
/// Everything that is not a cue-timing line is passed through untouched, including cue
/// numbers (valid WebVTT cue identifiers) and SRT's `<i>`/`<b>` markup (valid WebVTT
/// markup). Malformed timings are left as close to the original as possible rather than
/// dropped, on the theory that a slightly wrong cue beats a missing one.
pub fn srt_to_vtt(srt: &str) -> String {
    let trimmed = srt.strip_prefix('\u{feff}').unwrap_or(srt);

    // `str::lines` already handles CRLF; a lone CR (classic Mac line endings) needs a
    // pass of its own.
    let converted;
    let body = if trimmed.contains('\r') {
        converted = trimmed.replace("\r\n", "\n").replace('\r', "\n");
        converted.as_str()
    } else {
        trimmed
    };

    let mut out = String::with_capacity(body.len() + 16);
    out.push_str("WEBVTT\n\n");

    for line in body.lines() {
        if is_timing_line(line) {
            out.push_str(&convert_timing_line(line));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }

    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// A cue-timing line, as opposed to a caption that merely happens to contain an arrow.
/// Requires the arrow *and* a leading token that looks like a timestamp.
fn is_timing_line(line: &str) -> bool {
    if !line.contains("-->") {
        return false;
    }
    line.split_whitespace().next().is_some_and(|first| {
        first.contains(':') && first.starts_with(|c: char| c.is_ascii_digit())
    })
}

fn convert_timing_line(line: &str) -> String {
    let Some((start, rest)) = line.split_once("-->") else {
        return line.to_string();
    };

    // SRT sometimes carries display coordinates after the end timestamp
    // (`X1:040 X2:600 Y1:050 Y2:100`). WebVTT parses trailing tokens as cue settings and
    // these are not valid ones, so drop everything after the timestamp.
    let end = rest.split_whitespace().next().unwrap_or("");

    format!(
        "{} --> {}",
        normalize_timestamp(start.trim()),
        normalize_timestamp(end)
    )
}

/// Normalize a single timestamp to WebVTT's `HH:MM:SS.mmm`.
///
/// Handles the common SRT deviations: a comma separator, a one-digit hour, and a missing
/// hour or millisecond component. Anything it cannot parse gets the comma swap only.
fn normalize_timestamp(stamp: &str) -> String {
    let dotted = stamp.replace(',', ".");
    let (clock, millis) = match dotted.split_once('.') {
        Some((clock, millis)) => (clock, millis),
        None => (dotted.as_str(), "0"),
    };

    let mut parts = clock.split(':').collect::<Vec<_>>();
    if parts.len() == 2 {
        parts.insert(0, "0");
    }
    if parts.len() != 3 || !parts.iter().all(|p| digits_only(p)) || !digits_only(millis) {
        return dotted;
    }

    format!(
        "{:0>2}:{:0>2}:{:0>2}.{:0<3}",
        parts[0],
        parts[1],
        parts[2],
        millis.get(..millis.len().min(3)).unwrap_or(millis)
    )
}

fn digits_only(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Debug, Clone, Copy)]
struct AssFormat {
    field_count: usize,
    start: usize,
    end: usize,
    text: usize,
}

fn parse_ass_format_line(line: &str) -> Option<AssFormat> {
    let (head, rest) = line.trim().split_once(':')?;
    if !head.eq_ignore_ascii_case("format") {
        return None;
    }
    let fields: Vec<String> = rest
        .split(',')
        .map(|field| field.trim().to_ascii_lowercase())
        .collect();
    let start = fields.iter().position(|field| field == "start")?;
    let end = fields.iter().position(|field| field == "end")?;
    let text = fields.iter().position(|field| field == "text")?;
    Some(AssFormat {
        field_count: fields.len(),
        start,
        end,
        text,
    })
}

/// Convert SubStation Alpha (`.ass` / `.ssa`) text into SubRip.
///
/// Only `Dialogue:` events are emitted; styles and override blocks are stripped,
/// `\\N`/`\\n` become line breaks, `\\h` becomes a space, commas inside text are kept
/// intact, and vector drawing events (`{\\p1}`) are skipped. Malformed lines and
/// timestamps are ignored rather than aborting the file.
pub fn ass_to_srt(ass: &str) -> String {
    let trimmed = ass.strip_prefix('\u{feff}').unwrap_or(ass);
    let converted;
    let body = if trimmed.contains('\r') {
        converted = trimmed.replace("\r\n", "\n").replace('\r', "\n");
        converted.as_str()
    } else {
        trimmed
    };

    let mut format: Option<AssFormat> = None;
    let mut cues: Vec<(u64, u64, String)> = Vec::new();

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.eq_ignore_ascii_case("[v4 styles]") || line.eq_ignore_ascii_case("[v4+ styles]") {
            continue;
        }
        if let Some(parsed) = parse_ass_format_line(line) {
            format = Some(parsed);
            continue;
        }
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        if !head.trim().eq_ignore_ascii_case("dialogue") {
            continue;
        }
        // Both ASS (Layer first) and SSA (Marked first) have ten fields in the
        // standard Dialogue layout; a Format line supplies any variation.
        let format = format.unwrap_or(AssFormat {
            field_count: 10,
            start: 1,
            end: 2,
            text: 9,
        });
        let fields: Vec<&str> = rest
            .trim_start()
            .splitn(format.field_count, ',')
            .collect();
        let highest = format.start.max(format.end).max(format.text);
        if fields.len() <= highest {
            continue;
        }
        let Some(start) = parse_ass_timestamp(fields[format.start]) else {
            continue;
        };
        let Some(end) = parse_ass_timestamp(fields[format.end]) else {
            continue;
        };
        if end <= start {
            continue;
        }
        let Some(text) = ass_text_to_plain(fields[format.text]) else {
            continue;
        };
        cues.push((start, end, text));
    }

    cues.sort_by_key(|&(start, _, _)| start);
    let mut out = String::new();
    for (index, (start, end, text)) in cues.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let _ = writeln!(out, "{}", index + 1);
        let _ = writeln!(
            out,
            "{} --> {}",
            format_srt_timestamp(*start),
            format_srt_timestamp(*end)
        );
        let _ = writeln!(out, "{text}");
    }
    out
}

/// Convert SubStation Alpha text into WebVTT.
pub fn ass_to_vtt(ass: &str) -> String {
    srt_to_vtt(&ass_to_srt(ass))
}

fn parse_ass_timestamp(stamp: &str) -> Option<u64> {
    let stamp = stamp.trim();
    let mut parts = stamp.split(':');
    let hours: u64 = parts.next()?.trim().parse().ok()?;
    let minutes: u64 = parts.next()?.trim().parse().ok()?;
    let seconds_part = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let (seconds_part, fraction) = match seconds_part.split_once('.') {
        Some((seconds, fraction)) => (seconds, fraction),
        None => match seconds_part.split_once(',') {
            Some((seconds, fraction)) => (seconds, fraction),
            None => (seconds_part, ""),
        },
    };
    let seconds: u64 = seconds_part.trim().parse().ok()?;
    let fraction_digits: String = fraction
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    let millis = if fraction_digits.is_empty() {
        0
    } else {
        let milliseconds: String = fraction_digits.chars().take(3).collect();
        let value: u64 = milliseconds.parse().ok()?;
        match fraction_digits.len() {
            1 => value * 100,
            2 => value * 10,
            _ => value,
        }
    };
    Some(
        hours
            .saturating_mul(3_600_000)
            .saturating_add(minutes.saturating_mul(60_000))
            .saturating_add(seconds.saturating_mul(1_000))
            .saturating_add(millis),
    )
}

fn format_srt_timestamp(total_millis: u64) -> String {
    let hours = total_millis / 3_600_000;
    let remainder = total_millis % 3_600_000;
    let minutes = remainder / 60_000;
    let remainder = remainder % 60_000;
    let seconds = remainder / 1_000;
    let millis = remainder % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

fn has_drawing_override(block: &str) -> bool {
    let characters: Vec<char> = block.chars().collect();
    let mut index = 0usize;
    while index < characters.len() {
        if characters[index] == '\\' && characters.get(index + 1) == Some(&'p') {
            let mut digits = String::new();
            let mut cursor = index + 2;
            while let Some(character) = characters.get(cursor) {
                if character.is_ascii_digit() {
                    digits.push(*character);
                    cursor += 1;
                } else {
                    break;
                }
            }
            if !digits.is_empty() && digits.parse::<u32>().is_ok_and(|value| value > 0) {
                return true;
            }
        }
        index += 1;
    }
    false
}

fn ass_text_to_plain(text: &str) -> Option<String> {
    let mut without_overrides = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '{' {
            let mut block = String::new();
            let mut closed = false;
            for inner in characters.by_ref() {
                if inner == '}' {
                    closed = true;
                    break;
                }
                block.push(inner);
            }
            if closed && has_drawing_override(&block) {
                return None;
            }
        } else if character != '}' {
            without_overrides.push(character);
        }
    }

    let mut plain = String::with_capacity(without_overrides.len());
    let mut characters = without_overrides.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' {
            match characters.peek().copied() {
                Some('N') | Some('n') => {
                    characters.next();
                    plain.push('\n');
                }
                Some('h') => {
                    characters.next();
                    plain.push(' ');
                }
                _ => plain.push(character),
            }
        } else {
            plain.push(character);
        }
    }
    let trimmed = plain
        .trim_matches(|character| character == '\n' || character == '\r')
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cue text is author-supplied and arrives in every script there is; timing
    /// lines are indexed by byte offset, so malformed ones are fed in too.
    #[test]
    fn srt_conversion_survives_every_script_and_alignment() {
        for sample in crate::unicode_corpus::alignment_sweep() {
            let srt = format!("1\n00:00:01,000 --> 00:00:04,500\n{sample}\n");
            assert!(srt_to_vtt(&srt).starts_with("WEBVTT"));
            let malformed = format!("1\n{sample} --> {sample}\n{sample}\n");
            assert!(srt_to_vtt(&malformed).starts_with("WEBVTT"));
        }
    }

    #[test]
    fn converts_a_basic_cue() {
        let vtt = srt_to_vtt("1\n00:00:01,000 --> 00:00:04,500\nHello\n");
        assert_eq!(vtt, "WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.500\nHello\n");
    }

    #[test]
    fn strips_bom_and_normalizes_crlf() {
        let vtt = srt_to_vtt("\u{feff}1\r\n00:00:01,000 --> 00:00:02,000\r\nHi\r\n");
        assert!(vtt.starts_with("WEBVTT\n\n1\n"));
        assert!(!vtt.contains('\r'));
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.000"));
    }

    #[test]
    fn pads_a_single_digit_hour() {
        let vtt = srt_to_vtt("1\n0:00:01,000 --> 0:00:04,000\nHello\n");
        assert!(vtt.contains("00:00:01.000 --> 00:00:04.000"));
    }

    #[test]
    fn supplies_a_missing_hour_and_millis() {
        let vtt = srt_to_vtt("1\n00:01 --> 00:02,5\nHello\n");
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.500"));
    }

    #[test]
    fn drops_srt_display_coordinates() {
        let vtt = srt_to_vtt("1\n00:00:01,000 --> 00:00:04,000 X1:040 X2:600\nHello\n");
        assert!(vtt.contains("00:00:01.000 --> 00:00:04.000\n"));
        assert!(!vtt.contains("X1:040"));
    }

    #[test]
    fn leaves_caption_text_alone() {
        let vtt = srt_to_vtt("1\n00:00:01,000 --> 00:00:04,000\n<i>Ich w\u{fc}rde --> so</i>\n");
        assert!(vtt.contains("<i>Ich w\u{fc}rde --> so</i>"));
    }

    #[test]
    fn always_emits_a_signature_and_trailing_newline() {
        let vtt = srt_to_vtt("");
        assert_eq!(vtt, "WEBVTT\n\n");

        let unterminated = srt_to_vtt("1\n00:00:01,000 --> 00:00:02,000\nHi");
        assert!(unterminated.starts_with("WEBVTT\n\n"));
        assert!(unterminated.ends_with("Hi\n"));
    }

    #[test]
    fn passes_through_a_timing_line_it_cannot_parse() {
        let vtt = srt_to_vtt("1\n00:xx:01,000 --> 00:00:04,000\nHello\n");
        assert!(vtt.contains("00:xx:01.000 --> 00:00:04.000"));
    }

    #[test]
    fn converts_ass_dialogue_to_srt() {
        let ass = "\u{feff}[Script Info]\nTitle: Test\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.50,Default,,0,0,0,,{\\an8\\i1}Hello, {\\b1}world{\\b0}!\\NSecond line\\hhere\nComment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ignored\nDialogue: 0,0:00:07.5,0:00:08.25,Default,,0,0,0,,{\\p1}m 0 0 l 10 10\nDialogue: 0,1:02:03.04,1:02:05.06,Default,,0,0,0,,Later\nbad line\nDialogue: 0,notatime,0:00:01.00,Default,,0,0,0,,Nope\n";
        let srt = ass_to_srt(ass);
        assert!(srt.contains("1\n00:00:01,000 --> 00:00:04,500\nHello, world!\nSecond line here\n"));
        assert!(srt.contains("2\n01:02:03,040 --> 01:02:05,060\nLater\n"));
        assert!(!srt.contains("ignored"));
        assert!(!srt.contains("{\\"));
        assert!(!srt.contains("m 0 0"));
        assert!(!srt.contains("Nope"));

        let vtt = ass_to_vtt(ass);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:04.500"));
        assert!(vtt.contains("Hello, world!\nSecond line here"));
    }

    #[test]
    fn converts_ssa_v4_dialogue_without_layer_column() {
        let ssa = "[V4 Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n[Events]\nFormat: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0,0,0,,SSA text\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,No layer\n";
        let srt = ass_to_srt(ssa);
        assert!(srt.contains("1\n00:00:01,000 --> 00:00:02,000\nSSA text\n"));
        assert!(srt.contains("2\n00:00:03,000 --> 00:00:04,000\nNo layer\n"));
    }

    #[test]
    fn ass_tolerates_custom_format_columns_and_malformed_files() {
        let ass = "[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,Only text\n";
        assert_eq!(
            ass_to_srt(ass),
            "1\n00:00:01,000 --> 00:00:02,000\nOnly text\n"
        );
        assert_eq!(ass_to_srt("not an ass file\nDialogue: broken\n"), "");
        assert_eq!(ass_to_vtt("not an ass file\n"), "WEBVTT\n\n");
    }

    #[test]
    fn decodes_utf16_subtitle_bytes() {
        let text = "\u{feff}Dialogue: ass";
        let mut little = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            little.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_subtitle_text(&little), text);

        let mut big = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            big.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_subtitle_text(&big), text);
        assert_eq!(decode_subtitle_text(b"plain utf8"), "plain utf8");
    }
}
