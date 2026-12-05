//! Reading the text of an XML element.
//!
//! quick-xml does not hand an element's text over in one piece. Since 0.38 every
//! entity and character reference is an event of its own, so
//! `<ObjectID>Andy&apos;s Adventures</ObjectID>` reads as `Text("Andy")`,
//! `GeneralRef("apos")`, `Text("s Adventures")`, and a CDATA section is yet
//! another event. A reader that keeps the last `Text` it saw gets
//! `s Adventures`; one that keeps the first gets `Andy`. Both are wrong, and
//! quietly so: a folder whose name holds `'`, `&`, `<`, `>` or `"` round-trips
//! through every control point that escapes it correctly, and then is not found.
//!
//! [`push_text`] is the one place those pieces are put back together. A parser
//! collects into a `String` from an element's start to its end, and only then
//! looks at what it holds.

use quick_xml::{
    escape::resolve_xml_entity,
    events::{BytesRef, Event},
    Reader,
};

/// Append the text `event` carries to `out`: a run of characters, a CDATA
/// section, or a resolved entity or character reference. Says whether it was
/// one of those; any other event leaves `out` alone.
pub(crate) fn push_text(out: &mut String, event: &Event<'_>) -> bool {
    match event {
        Event::Text(text) => out.push_str(text),
        Event::CData(cdata) => out.push_str(cdata),
        Event::GeneralRef(reference) => push_reference(out, reference),
        _ => return false,
    }
    true
}

/// `&apos;` is `'`, `&#39;` and `&#x27;` are too. A reference that resolves to
/// nothing (an entity no DTD declared, or `&#0;`) is kept as written rather than
/// dropped, so the value at least says what the sender wrote.
fn push_reference(out: &mut String, reference: &BytesRef<'_>) {
    if let Ok(Some(character)) = reference.resolve_char_ref() {
        out.push(character);
    } else if let Some(value) = resolve_xml_entity(reference) {
        out.push_str(value);
    } else {
        out.push('&');
        out.push_str(reference);
        out.push(';');
    }
}

/// The text of the first element called `name`, whatever its namespace prefix,
/// with references resolved. Text inside nested child elements is not part of
/// it. `None` if there is no such element or the XML breaks before it ends.
pub(crate) fn element_text(xml: &str, name: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut text = String::new();
    // 0 until the element opens, then how many elements deep we are inside it.
    let mut depth = 0_usize;
    loop {
        let event = reader.read_event().ok()?;
        match &event {
            Event::Start(element) => {
                if depth > 0 || local_name(element.name().as_ref()) == name {
                    depth += 1;
                }
            }
            Event::Empty(element) if depth == 0 && local_name(element.name().as_ref()) == name => {
                return Some(String::new());
            }
            Event::End(_) if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some(text);
                }
            }
            Event::Eof => return None,
            event if depth == 1 => {
                push_text(&mut text, event);
            }
            _ => {}
        }
    }
}

/// `u:ObjectID` and `ObjectID` are the same element to us: Samsung sends
/// prefixed names, most others do not.
pub(crate) fn local_name(name: &str) -> &str {
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_text_resolves_every_reference_form() {
        let xml = "<a><ObjectID>Andy&apos;s &amp; Tom&#39;s &lt;Best&gt; &quot;Bits&#x22; \
                   &#x1F3AC;</ObjectID></a>";
        assert_eq!(
            element_text(xml, "ObjectID").as_deref(),
            Some(r#"Andy's & Tom's <Best> "Bits" 🎬"#)
        );
    }

    #[test]
    fn element_text_keeps_whitespace_around_references() {
        // With text trimming on, `Tom &amp; Jerry` used to come back as
        // `Tom&Jerry`: each piece around the reference was trimmed on its own.
        assert_eq!(
            element_text("<ObjectID>Tom &amp; Jerry</ObjectID>", "ObjectID").as_deref(),
            Some("Tom & Jerry")
        );
    }

    #[test]
    fn element_text_reads_cdata_and_prefixed_names() {
        let xml = "<u:Browse><u:ObjectID>video/<![CDATA[Andy's <x>]]>/end</u:ObjectID></u:Browse>";
        assert_eq!(
            element_text(xml, "ObjectID").as_deref(),
            Some("video/Andy's <x>/end")
        );
    }

    #[test]
    fn element_text_keeps_unknown_references_as_written() {
        assert_eq!(
            element_text("<a>x&nbsp;y&#0;z</a>", "a").as_deref(),
            Some("x&nbsp;y&#0;z")
        );
    }

    #[test]
    fn element_text_skips_child_elements_and_handles_absence() {
        assert_eq!(
            element_text("<a>one<b>two</b>three</a>", "a").as_deref(),
            Some("onethree")
        );
        assert_eq!(element_text("<a><b/></a>", "b").as_deref(), Some(""));
        assert_eq!(element_text("<a></a>", "a").as_deref(), Some(""));
        assert_eq!(element_text("<a>x</a>", "b"), None);
        assert_eq!(element_text("<a>x", "a"), None);
    }

    #[test]
    fn push_text_ignores_markup_events() {
        let mut out = String::new();
        assert!(!push_text(&mut out, &Event::Eof));
        assert!(out.is_empty());
    }

    #[test]
    fn element_text_survives_every_alignment() {
        for sample in crate::unicode_corpus::alignment_sweep() {
            let mut escaped = String::new();
            for character in sample.chars() {
                match character {
                    '&' => escaped.push_str("&amp;"),
                    '<' => escaped.push_str("&lt;"),
                    '>' => escaped.push_str("&gt;"),
                    '\'' => escaped.push_str("&apos;"),
                    '"' => escaped.push_str("&#34;"),
                    character => escaped.push(character),
                }
            }
            let xml = format!("<ObjectID>{escaped}</ObjectID>");
            assert_eq!(
                element_text(&xml, "ObjectID").as_deref(),
                Some(sample.as_str()),
                "{xml}"
            );
        }
    }
}
