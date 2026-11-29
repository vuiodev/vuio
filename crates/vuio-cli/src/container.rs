//! What the Docker image's entrypoint script did before it started the server,
//! done here because the image has no shell left to run one: started as root
//! with `PUID`/`PGID` set, give the directories the server writes to that user
//! and group, then become them.
//!
//! That is what lets `-v ./vuio-data:/data` work although Docker creates a
//! missing host directory owned by root, and what `PUID`/`PGID` in the Helm
//! values mean. A process that is not root (`docker run --user`, a pod's
//! `runAsUser`) is already who it should be and is left alone, and so is one
//! without either variable: root on a host stays root.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// The user and group the image has always run the server as.
const DEFAULT_ID: u32 = 1000;

/// Directories the server writes to, owned by the server's user before it drops
/// to it: the image's two volumes, and wherever `VUIO_DB_PATH` puts the index.
fn owned_dirs(db_path: Option<&str>) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/config"), PathBuf::from("/data")];
    if let Some(parent) = db_path
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .and_then(|path| Path::new(path).parent())
        .filter(|parent| parent.is_absolute() && *parent != Path::new("/"))
    {
        if !dirs.iter().any(|dir| dir == parent) {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

/// `PUID`/`PGID` as the entrypoint read them: unset or empty means 1000.
fn parse_id(name: &str, value: Option<&str>) -> Result<u32> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(DEFAULT_ID),
        Some(value) => value
            .parse()
            .with_context(|| format!("{name} must be a numeric id, not {value:?}")),
    }
}

/// Give every entry under `root` to `uid:gid`, without following symbolic
/// links, so a link in a volume cannot hand anything outside it to the server.
/// Returns how many entries it reached and how many of those could not be
/// changed: a read-only mount is not an error, only something to mention.
fn chown_tree(root: &Path, uid: u32, gid: u32) -> (usize, usize) {
    let (mut reached, mut failed) = (0, 0);
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        reached += 1;
        if std::os::unix::fs::lchown(&path, Some(uid), Some(gid)).is_err() {
            failed += 1;
        }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        match std::fs::read_dir(&path) {
            Ok(entries) => pending.extend(entries.flatten().map(|entry| entry.path())),
            Err(_) => failed += 1,
        }
    }
    (reached, failed)
}

/// Drop from root to `PUID:PGID` when both the process and the environment
/// ask for it. Called before the async runtime starts a single thread, so the
/// change covers the whole process.
pub fn drop_root_to_puid() -> Result<()> {
    let puid = std::env::var("PUID").ok();
    let pgid = std::env::var("PGID").ok();
    if puid.is_none() && pgid.is_none() {
        return Ok(());
    }
    // SAFETY: getuid has no preconditions and cannot fail.
    if unsafe { libc::getuid() } != 0 {
        return Ok(());
    }
    let uid = parse_id("PUID", puid.as_deref())?;
    let gid = parse_id("PGID", pgid.as_deref())?;
    if uid == 0 {
        // PUID=0 is a request to stay root.
        return Ok(());
    }

    let db_path = std::env::var("VUIO_DB_PATH").ok();
    for dir in owned_dirs(db_path.as_deref()) {
        if !dir.exists() {
            continue;
        }
        let (_, failed) = chown_tree(&dir, uid, gid);
        if failed > 0 {
            eprintln!(
                "warning: could not give {failed} entr{} under {} to {uid}:{gid}; the server may not be able to write there",
                if failed == 1 { "y" } else { "ies" },
                dir.display()
            );
        }
    }

    // SAFETY: plain system calls on integers, each result checked. The group
    // calls come first: once the user is not root they would be refused.
    unsafe {
        if libc::setgroups(0, std::ptr::null()) != 0 {
            bail!(
                "could not clear supplementary groups: {}",
                std::io::Error::last_os_error()
            );
        }
        if libc::setgid(gid) != 0 {
            bail!(
                "could not switch to group {gid}: {}",
                std::io::Error::last_os_error()
            );
        }
        if libc::setuid(uid) != 0 {
            bail!(
                "could not switch to user {uid}: {}",
                std::io::Error::last_os_error()
            );
        }
        // Proof it took: a process that dropped root cannot take it back.
        if libc::setuid(0) == 0 {
            bail!("still able to become root after switching to user {uid}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{chown_tree, owned_dirs, parse_id, DEFAULT_ID};
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;

    #[test]
    fn ids_are_read_as_the_entrypoint_read_them() {
        assert_eq!(parse_id("PUID", None).unwrap(), DEFAULT_ID);
        assert_eq!(parse_id("PUID", Some("")).unwrap(), DEFAULT_ID);
        assert_eq!(parse_id("PUID", Some(" 1001 ")).unwrap(), 1001);
        assert_eq!(parse_id("PGID", Some("0")).unwrap(), 0);
        let error = parse_id("PGID", Some("users")).unwrap_err().to_string();
        assert!(error.contains("PGID"), "{error}");
    }

    #[test]
    fn the_index_directory_is_owned_wherever_it_is() {
        let base = vec![PathBuf::from("/config"), PathBuf::from("/data")];
        assert_eq!(owned_dirs(None), base);
        assert_eq!(owned_dirs(Some("/data/vuio.db")), base, "already listed");
        assert_eq!(owned_dirs(Some("/config/media.db")), base);
        let mut with_db = base.clone();
        with_db.push(PathBuf::from("/srv/index"));
        assert_eq!(owned_dirs(Some("/srv/index/vuio.db")), with_db);
        assert_eq!(
            owned_dirs(Some("/vuio.db")),
            base,
            "never the root directory"
        );
        assert_eq!(owned_dirs(Some("vuio.db")), base, "nor a relative one");
        assert_eq!(owned_dirs(Some("  ")), base);
    }

    /// Run unprivileged, so the owner cannot change; what is checked is which
    /// entries the walk reaches. A link to a directory outside the volume must
    /// not take the walk out of it.
    #[test]
    fn the_walk_stays_inside_the_tree_and_follows_no_link() {
        let scratch = std::env::temp_dir().join(format!("vuio-chown-{}", uuid::Uuid::new_v4()));
        let inside = scratch.join("data");
        let outside = scratch.join("elsewhere");
        std::fs::create_dir_all(inside.join("artwork")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(inside.join("vuio.db"), b"").unwrap();
        std::fs::write(inside.join("artwork/1.jpg"), b"").unwrap();
        std::fs::write(outside.join("secret"), b"").unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("link")).unwrap();

        let me = std::fs::metadata(&inside).unwrap();
        // data, artwork, vuio.db, artwork/1.jpg and the link itself: had the
        // walk followed the link, `secret` would make six.
        assert_eq!(chown_tree(&inside, me.uid(), me.gid()), (5, 0));
        std::fs::remove_dir_all(&scratch).unwrap();
    }
}
