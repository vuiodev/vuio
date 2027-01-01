use super::*;

#[test]
fn renderer_urls_are_peer_bound_and_numeric() {
    let peer: IpAddr = "192.168.1.100".parse().unwrap();
    assert!(validate_renderer_url("http://192.168.1.100:8080/desc.xml", Some(peer)).is_ok());
    assert!(validate_renderer_url("http://192.168.1.101/desc.xml", Some(peer)).is_err());
    assert!(validate_renderer_url("http://localhost/desc.xml", None).is_err());
    assert!(validate_renderer_url("http://169.254.169.254/", None).is_err());
    assert!(validate_renderer_url("https://192.168.1.100/", None).is_err());
}

#[test]
fn transport_xml_escapes_nested_metadata_once() {
    let xml = build_transport_uri_soap(
        "SetAVTransportURI",
        "http://192.168.1.2/a?x=1&y=2",
        "A & <B>",
        "video/mp4",
    )
    .unwrap();
    assert!(xml.contains("A &amp;amp; &amp;lt;B&amp;gt;"));
    assert!(!xml.contains("<dc:title>A &"));
}

#[test]
fn transport_xml_can_omit_metadata_for_strict_renderers() {
    let xml = build_transport_uri_soap_with_metadata(
        "SetAVTransportURI",
        "http://192.168.1.2/media/7",
        "Episode 7",
        "video/x-matroska",
        false,
    )
    .unwrap();
    assert!(xml.contains("<CurrentURI>http://192.168.1.2/media/7</CurrentURI>"));
    assert!(xml.contains("<CurrentURIMetaData></CurrentURIMetaData>"));
    assert!(!xml.contains("DIDL-Lite"));
}

#[test]
fn renderer_description_resolves_references_in_names() {
    // quick-xml hands `Alex&apos;s TV` over as three pieces; keeping the first
    // one listed this renderer as "Alex".
    let description = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Alex&apos;s TV &amp; Sound &#x1F4FA;</friendlyName>
    <manufacturer>Panasonic Corporation</manufacturer>
    <modelName>VIERA &lt;2024&gt;</modelName>
    <modelNumber>2k15MTK</modelNumber>
    <modelDescription>UPnP Media Renderer 1.0</modelDescription>
    <UDN>uuid:4d696e69-444c-164e-9d41-b827eb000000</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType>
        <controlURL>/cm/control</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/upnp/control?service=AVTransport&amp;instance=0</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;
    assert_eq!(
        parse_renderer_description(description).unwrap(),
        Some(RendererDescription {
            friendly_name: "Alex's TV & Sound 📺".to_owned(),
            model_name: "VIERA <2024>".to_owned(),
            model_number: "2k15MTK".to_owned(),
            model_description: "UPnP Media Renderer 1.0".to_owned(),
            manufacturer: "Panasonic Corporation".to_owned(),
            control_url: "/upnp/control?service=AVTransport&instance=0".to_owned(),
            udn: "uuid:4d696e69-444c-164e-9d41-b827eb000000".to_owned(),
        })
    );
}

#[test]
fn renderer_description_without_av_transport_is_not_a_renderer() {
    let description = r#"<root><device>
      <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
      <friendlyName>Speaker</friendlyName>
      <serviceList><service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/rc</controlURL>
      </service></serviceList>
    </device></root>"#;
    assert_eq!(parse_renderer_description(description).unwrap(), None);
}

#[test]
fn renderer_response_values_are_unescaped() {
    assert_eq!(
        unescape_or_raw("http://192.168.1.2/a?x=1&amp;y=2"),
        "http://192.168.1.2/a?x=1&y=2"
    );
    // A renderer that sends a bare `&` gets its text back as it sent it.
    assert_eq!(unescape_or_raw("a & b"), "a & b");
}
