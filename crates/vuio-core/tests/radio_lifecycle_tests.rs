//! Starting and stopping a station is a sequence of awaits, so two requests
//! that arrive together can interleave inside it. What comes out has to be one
//! station on the air and nothing left running behind it.

#![cfg(feature = "radio")]

mod common;

use std::sync::Arc;
use vuio_core::database::{
    BroadcastMode, MediaFile, MediaRepository, RadioStationInput, RadioStationRepository,
};

/// Two simultaneous starts of one station must leave exactly one instance live
/// and take the other off the air.
///
/// Both used to get past the opening `stop` together and build a `Playout`
/// each. The second `insert` dropped the first from the map, but the playout
/// task holds an `Arc<Station>` of its own, so it kept reading files and
/// writing cursors with nothing left to cancel it — and a later `stop` reached
/// only the instance the map had kept.
#[tokio::test]
async fn two_simultaneous_starts_leave_one_station_on_the_air() {
    let temp = tempfile::tempdir().expect("temp dir");
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).expect("media dir");
    // The database stores canonical paths; the station's folder has to match,
    // and on macOS /var is a symlink to /private/var.
    let media = std::fs::canonicalize(&media).expect("canonical media dir");

    // A row is all `build_queue` reads; the playout task discovers the file is
    // not really audio on its own time, which is not what this test is about.
    let track = media.join("track.mp3");
    std::fs::write(&track, b"not really an mp3").expect("write track");

    let state = common::state_over(temp.path(), &media).await;
    state
        .database
        .store_media_file(&MediaFile::new(track, 17, "audio/mpeg".to_owned()))
        .await
        .expect("index track");

    let row = state
        .database
        .create_radio_station(&RadioStationInput {
            name: "test".to_owned(),
            genre: String::new(),
            folders: vec![media.to_string_lossy().into_owned()],
            mode: BroadcastMode::Loop,
        })
        .await
        .expect("create station");

    let radio = Arc::clone(&state.radio);
    let (first, second) = tokio::join!(radio.start(&state, &row), radio.start(&state, &row));
    let first = first.expect("first start");
    let second = second.expect("second start");

    assert_eq!(
        state.radio.live_count().await,
        1,
        "one station, one live instance"
    );
    assert_eq!(
        usize::from(!first.is_off_air()) + usize::from(!second.is_off_air()),
        1,
        "the instance the map did not keep must have been taken off the air"
    );

    // And stopping reaches whichever one survived.
    state.radio.stop(row.id).await;
    assert!(first.is_off_air() && second.is_off_air());
    assert_eq!(state.radio.live_count().await, 0);

    state.cancellation.cancel();
    state.background_tasks.close();
    state.background_tasks.wait().await;
}

/// A stop that arrives while a start is in flight must not be overtaken by it:
/// the station is either never installed or installed and then removed, but it
/// is never left broadcasting after a stop has been asked for and completed.
#[tokio::test]
async fn a_start_and_a_stop_do_not_interleave() {
    let temp = tempfile::tempdir().expect("temp dir");
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).expect("media dir");
    // The database stores canonical paths; the station's folder has to match,
    // and on macOS /var is a symlink to /private/var.
    let media = std::fs::canonicalize(&media).expect("canonical media dir");
    let track = media.join("track.mp3");
    std::fs::write(&track, b"not really an mp3").expect("write track");

    let state = common::state_over(temp.path(), &media).await;
    state
        .database
        .store_media_file(&MediaFile::new(track, 17, "audio/mpeg".to_owned()))
        .await
        .expect("index track");
    let row = state
        .database
        .create_radio_station(&RadioStationInput {
            name: "test".to_owned(),
            genre: String::new(),
            folders: vec![media.to_string_lossy().into_owned()],
            mode: BroadcastMode::Loop,
        })
        .await
        .expect("create station");

    let radio = Arc::clone(&state.radio);
    let (started, ()) = tokio::join!(radio.start(&state, &row), radio.stop(row.id));
    let started = started.expect("start");

    // Whichever order the lock granted, the map and the instance agree.
    assert_eq!(
        state.radio.live_count().await == 1,
        !started.is_off_air(),
        "a station is live exactly when the map holds it"
    );

    state.cancellation.cancel();
    state.background_tasks.close();
    state.background_tasks.wait().await;
}

/// A looping station whose files have gone — an unmounted share, a folder
/// emptied under it — must wait before trying its queue again.
///
/// Every track failed to open, the queue was rebuilt from rows that are all
/// still there, and the loop went straight round again: nothing anywhere on
/// that path waits. It span a core and wrote a warning per track per turn until
/// someone stopped it. The station stays on the air, because a share that comes
/// back should start playing again on its own.
#[tokio::test]
async fn a_station_whose_files_have_gone_waits_instead_of_spinning() {
    let temp = tempfile::tempdir().expect("temp dir");
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).expect("media dir");
    let media = std::fs::canonicalize(&media).expect("canonical media dir");

    // Indexed, and then removed from disk: exactly the state an unmounted share
    // leaves behind, and the one `build_queue` cannot tell from a healthy queue.
    let mut tracks = Vec::new();
    for index in 0..4 {
        let track = media.join(format!("track{index}.mp3"));
        std::fs::write(&track, b"not really an mp3").expect("write track");
        tracks.push(track);
    }

    let state = common::state_over(temp.path(), &media).await;
    for track in &tracks {
        state
            .database
            .store_media_file(&MediaFile::new(track.clone(), 17, "audio/mpeg".to_owned()))
            .await
            .expect("index track");
    }
    for track in &tracks {
        std::fs::remove_file(track).expect("unmount");
    }

    let row = state
        .database
        .create_radio_station(&RadioStationInput {
            name: "gone".to_owned(),
            genre: String::new(),
            folders: vec![media.to_string_lossy().into_owned()],
            mode: BroadcastMode::Loop,
        })
        .await
        .expect("create station");

    let station = state.radio.start(&state, &row).await.expect("start");

    // Long enough for a spinning task to have gone round hundreds of times, and
    // far short of the five seconds the first wait lasts.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(
        station.silent_passes(),
        1,
        "one pass produced nothing and the task is waiting, not looping"
    );
    assert!(
        !station.is_off_air(),
        "a share that comes back should find its station still there"
    );

    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(station.silent_passes(), 1, "still waiting, still one pass");

    state.radio.stop(row.id).await;
    state.cancellation.cancel();
    state.background_tasks.close();
    state.background_tasks.wait().await;
}

/// `seconds` of MPEG-1 Layer III frames at 128 kbit/s and 44.1 kHz. The
/// station frames them without decoding, so zeros serve for the audio.
fn silent_mp3(seconds: f64) -> Vec<u8> {
    const FRAME_LEN: usize = 417;
    let frames = (seconds * 44_100.0 / 1_152.0).ceil() as usize;
    let mut bytes = Vec::with_capacity(frames * FRAME_LEN);
    for _ in 0..frames {
        bytes.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        bytes.resize(bytes.len() + FRAME_LEN - 4, 0);
    }
    bytes
}

/// A track whose row is removed and indexed again comes back under a new id,
/// which the queue of ids being played does not hold. It must still be played
/// in the pass under way — for a linear station, the only pass there is.
///
/// The first track lasts long enough to still be on the air when the second is
/// indexed again; the other two are short, so the broadcast ends in about a
/// second and a half.
#[tokio::test]
async fn a_track_indexed_again_mid_pass_is_still_played() {
    let temp = tempfile::tempdir().expect("temp dir");
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).expect("media dir");
    let media = std::fs::canonicalize(&media).expect("canonical media dir");

    let mut tracks = Vec::new();
    for (name, seconds) in [("a", 3.0), ("b", 0.5), ("c", 0.5)] {
        let track = media.join(format!("{name}.mp3"));
        std::fs::write(&track, silent_mp3(seconds)).expect("write track");
        tracks.push(track);
    }

    let state = common::state_over(temp.path(), &media).await;
    for track in &tracks {
        state
            .database
            .store_media_file(&MediaFile::new(track.clone(), 1, "audio/mpeg".to_owned()))
            .await
            .expect("index track");
    }

    let row = state
        .database
        .create_radio_station(&RadioStationInput {
            name: "linear".to_owned(),
            genre: String::new(),
            folders: vec![media.to_string_lossy().into_owned()],
            mode: BroadcastMode::Linear,
        })
        .await
        .expect("create station");

    // The queue is built by the time `start` returns, so it holds `b`'s old id.
    let station = state.radio.start(&state, &row).await.expect("start");
    let mut playing = station.attach().now_playing;

    let old_id = state
        .database
        .get_file_by_path(&tracks[1])
        .await
        .expect("look up b")
        .expect("b is indexed")
        .id;
    assert!(state
        .database
        .remove_media_file(&tracks[1])
        .await
        .expect("remove b"));
    let new_id = state
        .database
        .store_media_file(&MediaFile::new(
            tracks[1].clone(),
            1,
            "audio/mpeg".to_owned(),
        ))
        .await
        .expect("index b again");
    assert_ne!(old_id, Some(new_id), "b must come back under a new id");

    let mut heard = vec![playing.borrow_and_update().path.clone()];
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !station.is_off_air() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the station never reached the end of its queue"
        );
        let wait = std::time::Duration::from_millis(50);
        if let Ok(Ok(())) = tokio::time::timeout(wait, playing.changed()).await {
            heard.push(playing.borrow_and_update().path.clone());
        }
    }

    let heard: Vec<String> = heard.into_iter().flatten().collect();
    let expected: Vec<String> = tracks
        .iter()
        .map(|track| track.to_string_lossy().into_owned())
        .collect();
    assert_eq!(heard, expected, "every track once, in order");

    state.cancellation.cancel();
    state.background_tasks.close();
    state.background_tasks.wait().await;
}

/// Two tracks indexed again in one pass, at different points, and a queue
/// re-read for each. A re-read rebuilds the queue from wherever the library
/// now sorts, so the ids the pass hands over must be every id it has dealt
/// with this pass, not the previous queue's slice: with only that slice, the
/// second rebuild lets a track the first part of the pass had played come
/// back and be broadcast a second time.
///
/// The first track lasts long enough for both re-indexings to happen while it
/// and its successor play; the later tracks are short, so the broadcast ends
/// in about seven seconds.
#[tokio::test]
async fn two_tracks_indexed_again_mid_pass_play_once_each() {
    let temp = tempfile::tempdir().expect("temp dir");
    let media = temp.path().join("media");
    std::fs::create_dir_all(&media).expect("media dir");
    let media = std::fs::canonicalize(&media).expect("canonical media dir");

    let mut tracks = Vec::new();
    for (name, seconds) in [("a", 3.0), ("b", 3.0), ("c", 0.5), ("d", 0.5)] {
        let track = media.join(format!("{name}.mp3"));
        std::fs::write(&track, silent_mp3(seconds)).expect("write track");
        tracks.push(track);
    }

    let state = common::state_over(temp.path(), &media).await;
    for track in &tracks {
        state
            .database
            .store_media_file(&MediaFile::new(track.clone(), 1, "audio/mpeg".to_owned()))
            .await
            .expect("index track");
    }

    let row = state
        .database
        .create_radio_station(&RadioStationInput {
            name: "linear".to_owned(),
            genre: String::new(),
            folders: vec![media.to_string_lossy().into_owned()],
            mode: BroadcastMode::Linear,
        })
        .await
        .expect("create station");

    // The queue is built by the time `start` returns, so it holds the ids of
    // `b` and `d` as first indexed.
    let station = state.radio.start(&state, &row).await.expect("start");
    let mut playing = station.attach().now_playing;

    let old_b_id = state
        .database
        .get_file_by_path(&tracks[1])
        .await
        .expect("look up b")
        .expect("b is indexed")
        .id;
    let old_d_id = state
        .database
        .get_file_by_path(&tracks[3])
        .await
        .expect("look up d")
        .expect("d is indexed")
        .id;

    // Retire `b`'s row and index the file again under a new id, while `a` —
    // whose three seconds the queue is still walking through — plays. The
    // re-read this forces finds `b`'s new id and holds `d`'s old id.
    assert!(state
        .database
        .remove_media_file(&tracks[1])
        .await
        .expect("remove b"));
    let new_b_id = state
        .database
        .store_media_file(&MediaFile::new(
            tracks[1].clone(),
            1,
            "audio/mpeg".to_owned(),
        ))
        .await
        .expect("index b again");
    assert_ne!(old_b_id, Some(new_b_id), "b must come back under a new id");

    let mut b_slot_seen = false;
    let mut d_reindexed = false;
    let mut heard = vec![playing.borrow_and_update().path.clone()];
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while !station.is_off_air() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the station never reached the end of its queue"
        );
        let wait = std::time::Duration::from_millis(50);
        let current = if let Ok(Ok(())) = tokio::time::timeout(wait, playing.changed()).await {
            let current = playing.borrow_and_update().path.clone();
            heard.push(current.clone());
            current
        } else {
            continue;
        };
        if !b_slot_seen && current == Some(tracks[1].to_string_lossy().into_owned()) {
            b_slot_seen = true;
            // The pass has ploughed through the re-read and is on `b`'s new id —
            // i.e. it now holds `d`'s old id. Retire that row and index the file
            // again too, so the second re-read is forced as well.
            assert!(state
                .database
                .remove_media_file(&tracks[3])
                .await
                .expect("remove d"));
            let new_d_id = state
                .database
                .store_media_file(&MediaFile::new(
                    tracks[3].clone(),
                    1,
                    "audio/mpeg".to_owned(),
                ))
                .await
                .expect("index d again");
            assert_ne!(old_d_id, Some(new_d_id), "d must come back under a new id");
            d_reindexed = true;
        }
    }
    assert!(d_reindexed, "d's second re-indexing must have happened");
    let d_path = tracks[3].to_string_lossy().into_owned();
    assert!(
        heard
            .iter()
            .any(|path| path.as_deref() == Some(d_path.as_str())),
        "d must still be played after its re-indexing"
    );

    let heard: Vec<String> = heard.into_iter().flatten().collect();
    let expected: Vec<String> = tracks
        .iter()
        .map(|track| track.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        heard, expected,
        "every track once, in order, across re-reads"
    );

    state.cancellation.cancel();
    state.background_tasks.close();
    state.background_tasks.wait().await;
}
