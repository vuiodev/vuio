use axum::{
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use tracing::{debug, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BrowseFlag {
    DirectChildren,
    Metadata,
}

#[derive(Debug, Clone)]
pub(super) struct BrowseParams {
    pub(super) object_id: String,
    pub(super) browse_flag: BrowseFlag,
    pub(super) starting_index: u32,
    pub(super) requested_count: u32,
}

const MAX_BROWSE_ITEMS_PER_RESPONSE: usize = 2_000;

pub(super) fn browse_page_limit(params: &BrowseParams) -> usize {
    if params.requested_count == 0 {
        MAX_BROWSE_ITEMS_PER_RESPONSE
    } else {
        (params.requested_count as usize).min(MAX_BROWSE_ITEMS_PER_RESPONSE)
    }
}

pub(super) fn browse_page_bounds(
    params: &BrowseParams,
    total_matches: usize,
) -> std::ops::Range<usize> {
    let start = (params.starting_index as usize).min(total_matches);
    let end = start
        .saturating_add(browse_page_limit(params))
        .min(total_matches);
    start..end
}

pub(super) fn soap_action(headers: &HeaderMap, body: &str) -> Result<String, Box<Response>> {
    let header_action = headers
        .get("soapaction")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_soap_action_header);
    let body_action = match body_soap_action(body) {
        Ok(action) => action,
        Err(message) => return Err(Box::new(invalid_soap_request(message))),
    };

    if let Some(header_action) = header_action {
        if header_action != body_action {
            return Err(Box::new(invalid_soap_request(
                "SOAPAction header does not match the SOAP body",
            )));
        }
        Ok(header_action)
    } else {
        Ok(body_action)
    }
}

fn parse_soap_action_header(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"');
    let action = value
        .rsplit_once('#')
        .map(|(_, action)| action)
        .unwrap_or(value)
        .trim();
    (!action.is_empty()).then(|| action.to_string())
}

fn body_soap_action(body: &str) -> Result<String, &'static str> {
    use quick_xml::{events::Event, Reader};

    let mut reader = Reader::from_str(body);
    let mut buffer = Vec::new();
    let mut in_body = false;
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element)) => {
                let qualified_name = element.name();
                let name = local_xml_name(qualified_name.as_ref());
                if in_body {
                    return Ok(name.to_string());
                }
                if name == "Body" {
                    in_body = true;
                }
            }
            Ok(Event::Empty(element)) if in_body => {
                return Ok(local_xml_name(element.name().as_ref()).to_string());
            }
            Ok(Event::End(element)) if local_xml_name(element.name().as_ref()) == "Body" => break,
            Ok(Event::Eof) => break,
            Err(_) => return Err("Malformed SOAP XML"),
            _ => {}
        }
        buffer.clear();
    }
    Err("SOAP body has no action element")
}

pub(super) fn xml_element_text(body: &str, expected_name: &str) -> Option<String> {
    crate::xml_text::element_text(body, expected_name)
}

fn local_xml_name(name: &str) -> &str {
    crate::xml_text::local_name(name)
}

fn invalid_soap_request(message: &'static str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message,
    )
        .into_response()
}

pub(super) fn parse_browse_params(body: &str) -> BrowseParams {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(body);
    let mut object_id = "0".to_string();
    let mut browse_flag = BrowseFlag::DirectChildren;
    let mut starting_index = 0_u32;
    let mut requested_count = 0_u32;
    let mut current_element = String::new();
    // An element's text arrives in pieces (`Andy`, `&apos;`, `s Adventures`), so
    // it is collected up to the end tag and only read there. See `xml_text`.
    let mut text = String::new();

    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(error) => {
                warn!("Error parsing XML: {}, falling back to defaults", error);
                break;
            }
        };
        match &event {
            Event::Start(element) => {
                // Strip namespace prefixes (e.g. u:ObjectID) — Samsung often sends
                // fully-qualified SOAP element names that must still match.
                current_element = local_xml_name(element.name().as_ref()).to_string();
                text.clear();
            }
            Event::End(element) => {
                if local_xml_name(element.name().as_ref()) == current_element {
                    let value = text.trim();
                    match current_element.as_str() {
                        "ObjectID" => {
                            object_id = if value.is_empty() {
                                "0".to_string()
                            } else {
                                value.to_string()
                            };
                        }
                        "BrowseFlag" => {
                            browse_flag = match value {
                                "BrowseMetadata" => BrowseFlag::Metadata,
                                _ => BrowseFlag::DirectChildren,
                            };
                        }
                        "StartingIndex" => {
                            starting_index = value.parse().unwrap_or_else(|error| {
                                warn!("Failed to parse StartingIndex '{}': {}", value, error);
                                0
                            });
                        }
                        "RequestedCount" => {
                            requested_count = value.parse().unwrap_or_else(|error| {
                                warn!("Failed to parse RequestedCount '{}': {}", value, error);
                                0
                            });
                        }
                        _ => {}
                    }
                }
                current_element.clear();
                text.clear();
            }
            Event::Eof => break,
            event => {
                crate::xml_text::push_text(&mut text, event);
            }
        }
    }

    debug!(
        "Parsed browse params - ObjectID: '{}', BrowseFlag: {:?}, StartingIndex: {}, RequestedCount: {}",
        object_id, browse_flag, starting_index, requested_count
    );
    BrowseParams {
        object_id,
        browse_flag,
        starting_index,
        requested_count,
    }
}
