use super::*;

/// BrowseMetadata for a media item: its own DIDL, with its `<res>` and its
/// subtitle advertisement.
///
/// Samsung televisions also ask this for the item they are about to play.
/// Answering with a container leaves them without those elements, so a
/// positive numeric object id that resolves to a file row is answered here
/// rather than falling through to `handle_browse_metadata`.
///
/// Returns `None` when the object id names no media file, so the caller falls
/// through to container metadata (and to the BASICVIEW alias mapping).
pub(super) async fn handle_media_item_metadata<D: DatabaseManager + 'static>(
    object_id: &str,
    state: &AppState<D>,
) -> Option<Response> {
    use crate::web::xml::generate_media_item_metadata_response;

    let file_id = object_id.parse::<i64>().ok().filter(|id| *id > 0)?;
    let file = state
        .database
        .get_file_by_id(file_id)
        .await
        .ok()
        .flatten()?;
    let context = super::music::render_context(state).await;
    let response = generate_media_item_metadata_response("0", &file, &context);
    Some(
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/xml; charset=utf-8"),
                (header::HeaderName::from_static("ext"), ""),
            ],
            response,
        )
            .into_response(),
    )
}

/// BrowseMetadata for a single container. Samsung TVs call this before opening
/// folders and use `childCount` to decide whether the folder is empty.
pub(super) async fn handle_browse_metadata<D: DatabaseManager + 'static>(
    params: &BrowseParams,
    state: &AppState<D>,
) -> Response {
    use crate::web::xml::generate_container_metadata_response;

    let update_id = state.content_update_id.load(Ordering::SeqCst);
    let (parent_id, title, class, child_count) =
        resolve_container_metadata(&params.object_id, state).await;
    let response = generate_container_metadata_response(
        &params.object_id,
        &parent_id,
        &title,
        class,
        child_count,
        update_id,
    );
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/xml; charset=utf-8"),
            (header::HeaderName::from_static("ext"), ""),
        ],
        response,
    )
        .into_response()
}

pub(super) async fn resolve_container_metadata<D: DatabaseManager + 'static>(
    object_id: &str,
    state: &AppState<D>,
) -> (String, String, &'static str, usize) {
    use crate::web::xml::container_class::STORAGE_FOLDER;

    if object_id == "0" {
        let child_count = if folders_at_root(state) {
            count_media_folder_children(state, "", "").await
        } else {
            4 // Video, Music, Pictures, Radio
        };
        return (
            "-1".to_string(),
            state.current_config().server.name.clone(),
            STORAGE_FOLDER,
            child_count,
        );
    }

    if object_id == "video" {
        let count = count_media_folder_children(state, "video/", "").await;
        return (
            "0".to_string(),
            "Video".to_string(),
            STORAGE_FOLDER,
            count.max(1),
        );
    }
    if object_id == "image" {
        let count = count_media_folder_children(state, "image/", "").await;
        return (
            "0".to_string(),
            "Pictures".to_string(),
            STORAGE_FOLDER,
            count.max(1),
        );
    }
    if object_id == "radio" {
        return (
            "0".to_string(),
            "Radio".to_string(),
            STORAGE_FOLDER,
            1,
        );
    }

    // Folder titles come from the id, whose names are encoded and whose
    // leading `d<n>` names a library rather than a folder.
    let libraries = state.media_directories.read().await.clone();

    // A folder under the folders layout's root, counted unfiltered, as its
    // listing is.
    if let Some(path) = root_folder_path(object_id) {
        let count = count_media_folder_children(state, "", path).await;
        let parent = object_id.rsplit_once('/').map_or("0", |(parent, _)| parent);
        let title = folder_title(&libraries, path).unwrap_or_else(|| object_id.to_string());
        return (parent.to_string(), title, STORAGE_FOLDER, count.max(1));
    }

    // Music containers describe themselves, so their title, parent and class
    // come from the same place the browse response builds them from. Samsung
    // decides a folder is empty from childCount, so a container that is known
    // to hold something must never report zero.
    if let Some(audio_path) = object_id.strip_prefix("audio") {
        let audio_path = audio_path.trim_start_matches('/');
        match parse_music_path(audio_path) {
            Some(MusicNode::Folders(folder)) if !folder.is_empty() => {
                let count = count_media_folder_children(state, "audio/", &folder).await;
                let title = folder_title(&libraries, &folder);
                let node = MusicNode::Folders(folder);
                let title = title.unwrap_or_else(|| node.title());
                return (node.parent_id(), title, node.class(), count.max(1));
            }
            Some(node) => {
                let count = music_child_count(&node, state).await;
                let title = display_title(&node, state).await;
                return (node.parent_id(), title, node.class(), count);
            }
            // An id that names no node is a folder path minted before the
            // tree grew its `folders/` segment. It still browses as one, so it
            // is still counted as one — with the audio filter, which the
            // generic branch below has no way to apply.
            None => {
                let count = count_media_folder_children(state, "audio/", audio_path).await;
                let parent = object_id
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_else(|| "audio".to_string());
                let title =
                    folder_title(&libraries, audio_path).unwrap_or_else(|| "Music".to_string());
                return (parent, title, STORAGE_FOLDER, count.max(1));
            }
        }
    }

    let (media_filter, path_prefix, parent_id, title) = if let Some(rest) =
        object_id.strip_prefix("video")
    {
        let rest = rest.trim_start_matches('/');
        let title = folder_title(&libraries, rest).unwrap_or_else(|| "Video".to_string());
        let parent = if rest.is_empty() {
            "0".to_string()
        } else if let Some((parent, _)) = object_id.rsplit_once('/') {
            parent.to_string()
        } else {
            "0".to_string()
        };
        ("video/", rest.to_string(), parent, title)
    } else if let Some(rest) = object_id.strip_prefix("image") {
        let rest = rest.trim_start_matches('/');
        let title = folder_title(&libraries, rest).unwrap_or_else(|| "Pictures".to_string());
        let parent = object_id
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_else(|| "0".to_string());
        ("image/", rest.to_string(), parent, title)
    } else {
        let title = folder_title(&libraries, object_id).unwrap_or_else(|| object_id.to_string());
        let parent = object_id
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_else(|| "0".to_string());
        ("", object_id.to_string(), parent, title)
    };

    let count = count_media_folder_children(state, media_filter, &path_prefix).await;
    (
        parent_id,
        title,
        crate::web::xml::container_class::STORAGE_FOLDER,
        count.max(1),
    )
}

/// How many children a music container has, for BrowseMetadata.
///
/// A track listing reports at least one rather than counting rows: Samsung only
/// uses the number to decide whether the container is worth opening, and
/// counting every track of every album to answer a probe is not worth it.
async fn music_child_count<D: DatabaseManager + 'static>(
    node: &MusicNode,
    state: &AppState<D>,
) -> usize {
    if node.track_query().is_some() {
        return 1;
    }
    match child_containers(node, state).await {
        Ok(containers) => containers.len().max(1),
        Err(error) => {
            warn!(%error, "failed to count music container children for BrowseMetadata");
            1
        }
    }
}

pub(super) async fn count_media_folder_children<D: DatabaseManager + 'static>(
    state: &AppState<D>,
    media_type_filter: &str,
    path_prefix_str: &str,
) -> usize {
    let monitored_dirs = state.media_directories.read().await.clone();
    let unavailable_roots = state.unavailable_roots.read().await.clone();
    if path_prefix_str.is_empty() && monitored_dirs.len() > 1 {
        return monitored_dirs
            .iter()
            .filter(|dir| {
                let path = PathBuf::from(&dir.path);
                path.is_dir() && !unavailable_roots.contains(&path)
            })
            .count();
    }

    let Some(browse_path) = folder_on_disk(state, &monitored_dirs, path_prefix_str) else {
        return 0;
    };

    if !browse_path.is_dir()
        || unavailable_roots
            .iter()
            .any(|root| browse_path.starts_with(root))
    {
        return 0;
    }

    let canonical_browse_path = match state.filesystem_manager.get_canonical_path(&browse_path) {
        Ok(canonical) => PathBuf::from(canonical),
        Err(_) => state.filesystem_manager.normalize_path(&browse_path),
    };
    let canonical_parent = canonical_browse_path.to_string_lossy().into_owned();
    let mime_family = media_type_filter.to_owned();
    let database = state.database.clone();
    match database
        .read(move |session| {
            let dirs = session
                .visit_direct_subdirectories(
                    &canonical_parent,
                    (!mime_family.is_empty()).then_some(mime_family.as_str()),
                    0,
                    0,
                    |_| Ok(()),
                )?
                .matched;
            let files = session
                .visit_files(
                    &crate::database::MediaFileQuery::Directory {
                        path: canonical_parent.clone(),
                        mime_family: (!mime_family.is_empty()).then_some(mime_family),
                    },
                    0,
                    0,
                    |_| Ok(()),
                )?
                .matched;
            Ok(dirs + files)
        })
        .await
    {
        Ok(count) => count,
        Err(error) => {
            warn!(%error, "failed to count container children for BrowseMetadata");
            1
        }
    }
}

