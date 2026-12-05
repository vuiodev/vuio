use super::*;

#[test]
fn soap_action_ignores_action_names_in_comments() {
    let headers = HeaderMap::new();
    let body = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><!-- <u:Browse/> --><u:GetSystemUpdateID xmlns:u="urn:test"/></s:Body></s:Envelope>"#;
    assert_eq!(soap_action(&headers, body).unwrap(), "GetSystemUpdateID");
}

#[test]
fn soap_action_rejects_header_body_mismatch() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "soapaction",
        "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\""
            .parse()
            .unwrap(),
    );
    let body = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:GetSystemUpdateID xmlns:u="urn:test"/></s:Body></s:Envelope>"#;
    assert!(soap_action(&headers, body).is_err());
}

#[test]
fn test_parse_browse_params_valid_xml() {
    let xml_body = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
    <s:Body>
        <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
            <ObjectID>video/movies</ObjectID>
            <BrowseFlag>BrowseDirectChildren</BrowseFlag>
            <Filter>*</Filter>
            <StartingIndex>10</StartingIndex>
            <RequestedCount>25</RequestedCount>
            <SortCriteria></SortCriteria>
        </u:Browse>
    </s:Body>
</s:Envelope>"#;

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "video/movies");
    assert_eq!(params.starting_index, 10);
    assert_eq!(params.requested_count, 25);
}

#[test]
fn test_parse_browse_params_minimal_xml() {
    let xml_body = r#"<ObjectID>0</ObjectID><StartingIndex>0</StartingIndex><RequestedCount>0</RequestedCount>"#;

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "0");
    assert_eq!(params.starting_index, 0);
    assert_eq!(params.requested_count, 0);
}

#[test]
fn test_parse_browse_params_missing_elements() {
    let xml_body = r#"<ObjectID>audio/artists</ObjectID>"#;

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "audio/artists");
    assert_eq!(params.starting_index, 0); // Default value
    assert_eq!(params.requested_count, 0); // Default value
}

#[test]
fn test_parse_browse_params_invalid_numbers() {
    let xml_body = r#"<ObjectID>test</ObjectID><StartingIndex>invalid</StartingIndex><RequestedCount>not_a_number</RequestedCount>"#;

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "test");
    assert_eq!(params.starting_index, 0); // Falls back to default
    assert_eq!(params.requested_count, 0); // Falls back to default
}

#[test]
fn test_parse_browse_params_empty_xml() {
    let xml_body = "";

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "0"); // Default value
    assert_eq!(params.starting_index, 0); // Default value
    assert_eq!(params.requested_count, 0); // Default value
}

#[test]
fn test_parse_browse_params_malformed_xml() {
    let xml_body =
        r#"<ObjectID>test</ObjectID><StartingIndex>5<RequestedCount>10</RequestedCount>"#;

    let params = parse_browse_params(xml_body);
    // Should handle malformed XML gracefully and extract what it can
    assert_eq!(params.object_id, "test");
    // The parser should still work despite the malformed StartingIndex tag
}

#[test]
fn test_parse_browse_params_with_whitespace() {
    let xml_body = r#"
        <ObjectID>  video/series  </ObjectID>
        <StartingIndex>  5  </StartingIndex>
        <RequestedCount>  15  </RequestedCount>
        "#;

    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "video/series"); // Should be trimmed
    assert_eq!(params.starting_index, 5);
    assert_eq!(params.requested_count, 15);
}

#[test]
fn test_parse_browse_params_performance_comparison() {
    // This test demonstrates that the new XML parser handles complex XML correctly
    // while the old string-based approach would be fragile
    let complex_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"
            s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
    <s:Body>
        <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
            <ObjectID>video/movies/action</ObjectID>
            <BrowseFlag>BrowseDirectChildren</BrowseFlag>
            <Filter>dc:title,dc:date,upnp:class,res@duration,res@size</Filter>
            <StartingIndex>100</StartingIndex>
            <RequestedCount>50</RequestedCount>
            <SortCriteria>+dc:title</SortCriteria>
        </u:Browse>
    </s:Body>
</s:Envelope>"#;

    let params = parse_browse_params(complex_xml);
    assert_eq!(params.object_id, "video/movies/action");
    assert_eq!(params.starting_index, 100);
    assert_eq!(params.requested_count, 50);
}

/// Issue #74: a Panasonic TV echoes a folder's id back escaped, as XML says it
/// must. quick-xml splits `Andy&apos;s` into three events, and the parser kept
/// only the last, so it looked up `s Adventures` and found an empty folder.
#[test]
fn browse_params_resolve_references_in_object_id() {
    let xml_body = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
 <s:Body>
  <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
   <ObjectID>video/potty viewing/Andy&apos;s Adventures</ObjectID>
   <BrowseFlag>BrowseDirectChildren</BrowseFlag>
   <Filter>dc:title,dc:date,res</Filter>
   <StartingIndex>0</StartingIndex>
   <RequestedCount>20</RequestedCount>
   <SortCriteria>+upnp:class,+dc:date</SortCriteria>
  </u:Browse>
 </s:Body>
</s:Envelope>"#;
    let params = parse_browse_params(xml_body);
    assert_eq!(params.object_id, "video/potty viewing/Andy's Adventures");
    assert_eq!(params.requested_count, 20);

    for (escaped, expected) in [
        ("Tom &amp; Jerry", "Tom & Jerry"),
        ("&lt;b&gt; &quot;q&quot;", "<b> \"q\""),
        ("Andy&#39;s &#x26; co", "Andy's & co"),
        ("<![CDATA[Andy's & co]]>", "Andy's & co"),
        // Only the id as a whole is trimmed, after the references resolve.
        ("Andy&apos;s &#32;\n ", "Andy's"),
    ] {
        let params = parse_browse_params(&format!(
            "<u:Browse><u:ObjectID>video/{escaped}</u:ObjectID><BrowseFlag>BrowseMetadata</BrowseFlag></u:Browse>"
        ));
        assert_eq!(params.object_id, format!("video/{expected}"), "{escaped}");
        assert_eq!(params.browse_flag, BrowseFlag::Metadata);
    }
}

#[test]
fn browse_params_treat_empty_object_id_as_root() {
    for body in [
        "<ObjectID></ObjectID>",
        "<ObjectID/>",
        "<ObjectID>  </ObjectID>",
    ] {
        assert_eq!(parse_browse_params(body).object_id, "0", "{body}");
    }
}

#[test]
fn bookmark_object_id_resolves_references() {
    let body =
        "<u:X_SetBookmark><ObjectID>&#52;2</ObjectID><PosSecond>90</PosSecond></u:X_SetBookmark>";
    assert_eq!(xml_element_text(body, "ObjectID").as_deref(), Some("42"));
    assert_eq!(xml_element_text(body, "PosSecond").as_deref(), Some("90"));
}

/// An object id must survive the round trip through a control point.
fn round_trip(node: MusicNode) {
    let id = node.object_id();
    let audio_path = id.strip_prefix("audio").unwrap().trim_start_matches('/');
    assert_eq!(
        parse_music_path(audio_path),
        Some(node.clone()),
        "id {id} did not parse back to {node:?}"
    );
}

#[test]
fn music_ids_round_trip_through_every_node_shape() {
    round_trip(MusicNode::Root);
    round_trip(MusicNode::AllMusic);

    round_trip(MusicNode::ArtistList);
    round_trip(MusicNode::Artist("Metallica".into()));
    round_trip(MusicNode::ArtistAll("Metallica".into()));
    round_trip(MusicNode::ArtistAlbum(
        "Metallica".into(),
        "Ride the Lightning".into(),
    ));

    round_trip(MusicNode::AlbumArtistList);
    round_trip(MusicNode::AlbumArtist("Various Artists".into()));
    round_trip(MusicNode::AlbumArtistAll("Various Artists".into()));
    round_trip(MusicNode::AlbumArtistAlbum(
        "Various Artists".into(),
        "Now 42".into(),
    ));

    round_trip(MusicNode::AlbumList);
    round_trip(MusicNode::Album("Ride the Lightning".into()));

    round_trip(MusicNode::GenreList);
    round_trip(MusicNode::Genre("Metal".into()));
    round_trip(MusicNode::GenreAll("Metal".into()));
    round_trip(MusicNode::GenreArtist("Metal".into(), "Metallica".into()));
    round_trip(MusicNode::GenreArtistAll("Metal".into(), "Metallica".into()));
    round_trip(MusicNode::GenreArtistAlbum(
        "Metal".into(),
        "Metallica".into(),
        "Ride the Lightning".into(),
    ));

    round_trip(MusicNode::YearList);
    round_trip(MusicNode::Year(1984));

    round_trip(MusicNode::PlaylistList);
    round_trip(MusicNode::Playlist(7));

    round_trip(MusicNode::Folders(String::new()));
    round_trip(MusicNode::Folders("Rock/Live".into()));
}

/// A slash in a tag value is why the segments are encoded at all: without it
/// the artist "AC/DC" is indistinguishable from an artist "AC" holding an
/// album "DC".
#[test]
fn a_slash_in_a_tag_value_stays_inside_its_segment() {
    let node = MusicNode::Artist("AC/DC".into());
    assert_eq!(node.object_id(), "audio/artists/AC%2FDC");
    round_trip(node);

    round_trip(MusicNode::ArtistAlbum(
        "AC/DC".into(),
        "Back in Black".into(),
    ));
    round_trip(MusicNode::GenreArtistAlbum(
        "Rock/Metal".into(),
        "AC/DC".into(),
        "Who Made Who".into(),
    ));
}

/// Percent signs must not be read as the escapes the decoder introduces.
#[test]
fn a_percent_in_a_tag_value_is_not_read_as_an_escape() {
    let node = MusicNode::Album("50% More".into());
    assert_eq!(node.object_id(), "audio/albums/50%25 More");
    round_trip(node);

    // The classic failure: a literal "%2F" in a name decoding to a slash.
    round_trip(MusicNode::Artist("%2F".into()));
}

/// The reserved segment cannot be forged by a tag value, because the encoder
/// escapes the character that introduces it.
#[test]
fn an_album_named_like_the_reserved_segment_still_resolves() {
    let album = MusicNode::ArtistAlbum("Metallica".into(), "!all".into());
    assert_eq!(album.object_id(), "audio/artists/Metallica/%21all");
    round_trip(album);

    // And the reserved segment itself still means All Songs.
    assert_eq!(
        parse_music_path("artists/Metallica/!all"),
        Some(MusicNode::ArtistAll("Metallica".into()))
    );
}

#[test]
fn music_nodes_report_their_parent_and_class() {
    use crate::web::xml::container_class;

    let album = MusicNode::ArtistAlbum("Metallica".into(), "Ride the Lightning".into());
    assert_eq!(album.parent_id(), "audio/artists/Metallica");
    assert_eq!(album.class(), container_class::MUSIC_ALBUM);

    assert_eq!(
        MusicNode::Artist("Metallica".into()).class(),
        container_class::MUSIC_ARTIST
    );
    assert_eq!(
        MusicNode::Genre("Metal".into()).class(),
        container_class::MUSIC_GENRE
    );
    assert_eq!(
        MusicNode::Playlist(1).class(),
        container_class::PLAYLIST
    );
    // A genre's artist is still an artist container.
    assert_eq!(
        MusicNode::GenreArtist("Metal".into(), "Metallica".into()).class(),
        container_class::MUSIC_ARTIST
    );
    // The category lists themselves are plain folders.
    assert_eq!(
        MusicNode::ArtistList.class(),
        container_class::STORAGE_FOLDER
    );
    assert_eq!(MusicNode::ArtistList.parent_id(), "audio");
    assert_eq!(MusicNode::Root.parent_id(), "0");
}

/// Only the leaves list tracks; every other node lists containers.
#[test]
fn track_listings_are_the_leaves_of_the_tree() {
    assert!(MusicNode::AllMusic.track_query().is_some());
    assert!(MusicNode::ArtistAll("A".into()).track_query().is_some());
    assert!(MusicNode::ArtistAlbum("A".into(), "B".into())
        .track_query()
        .is_some());
    assert!(MusicNode::Album("B".into()).track_query().is_some());
    assert!(MusicNode::Year(1984).track_query().is_some());
    assert!(MusicNode::Playlist(1).track_query().is_some());

    assert!(MusicNode::Root.track_query().is_none());
    assert!(MusicNode::ArtistList.track_query().is_none());
    assert!(MusicNode::Artist("A".into()).track_query().is_none());
    assert!(MusicNode::Genre("G".into()).track_query().is_none());
    assert!(MusicNode::GenreArtist("G".into(), "A".into())
        .track_query()
        .is_none());
}

/// An album under an artist must be constrained by that artist, or two records
/// sharing a title merge into one listing.
#[test]
fn an_album_reached_through_an_artist_is_scoped_to_it() {
    use crate::database::MediaFileQuery;

    let query = MusicNode::ArtistAlbum("Metallica".into(), "Greatest Hits".into())
        .track_query()
        .unwrap();
    match query {
        MediaFileQuery::Music {
            artist,
            album,
            exclude_radio,
            ..
        } => {
            assert_eq!(artist.as_deref(), Some("Metallica"));
            assert_eq!(album.as_deref(), Some("Greatest Hits"));
            assert!(exclude_radio, "radio streams are not music library tracks");
        }
        other => panic!("unexpected query: {other:?}"),
    }

    let query = MusicNode::GenreArtistAlbum("Metal".into(), "Metallica".into(), "X".into())
        .track_query()
        .unwrap();
    match query {
        MediaFileQuery::Music {
            genre,
            artist,
            album,
            ..
        } => {
            assert_eq!(genre.as_deref(), Some("Metal"));
            assert_eq!(artist.as_deref(), Some("Metallica"));
            assert_eq!(album.as_deref(), Some("X"));
        }
        other => panic!("unexpected query: {other:?}"),
    }
}

/// An id that names no node is browsed as a folder, so object ids minted by
/// older versions keep working.
#[test]
fn an_unrecognized_music_path_is_not_a_node() {
    assert_eq!(parse_music_path("artists/A/B/C/D"), None);
    assert_eq!(parse_music_path("nonsense/deep/path"), None);
    assert_eq!(parse_music_path("years/not-a-year"), None);
    assert_eq!(parse_music_path("playlists/not-a-number"), None);
    // "!all" is a structural segment, never a tag value.
    assert_eq!(parse_music_path("artists/!all"), None);
}

#[test]
fn folder_titles_decode_names_and_name_libraries() {
    let library = |path: &str| crate::config::MonitoredDirectoryConfig {
        path: path.to_owned(),
        recursive: true,
        case_sensitive: None,
        extensions: None,
        exclude_patterns: None,
        validation_mode: crate::config::ValidationMode::Skip,
    };
    let libraries = [library("/media/Films"), library("/media/Series")];

    assert_eq!(folder_title(&libraries, "d1").as_deref(), Some("Series"));
    assert_eq!(
        folder_title(&libraries, "d1/Kids/Andy%27s Adventures").as_deref(),
        Some("Andy's Adventures")
    );
    // A folder really called `d0` is spelled `%640` and is itself.
    assert_eq!(folder_title(&libraries, "d0/%640").as_deref(), Some("d0"));
    assert_eq!(folder_title(&libraries, "%640").as_deref(), Some("d0"));
    assert_eq!(
        folder_title(&libraries, "Movies/").as_deref(),
        Some("Movies")
    );
    assert_eq!(folder_title(&libraries, ""), None);
    assert_eq!(folder_title(&libraries, "a/%2E%2E"), None);
}
