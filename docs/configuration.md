# Configuration Guide

VuIO uses a declarative TOML configuration file on native platforms.

- **Default path:** `./config/config.toml`
- **Systemd package path:** `/etc/vuio/vuio.toml`

Everything in this file can also be edited directly from the web dashboard's **Admin** tab, which writes back to this file in place while preserving your comments. When running in a Docker container configured by environment variables, the Admin tab is read-only.

Command-line flags (`--port`, `--name`, `-m`) layer on top of the file rather than replacing it. They win for the run they were given in, while the configuration file remains editable.

---

## Live Hot-Reload vs. Restart Requirements

Almost nothing in VuIO requires a restart. Of the 25 configuration settings, 21 apply to the running server dynamically in place:

| Behavior | Settings | Details |
|---|---|---|
| **Live Hot-Reload** (Instant) | 21 settings (Ports, network interfaces, auth settings, file monitoring, SSDP/mDNS announcements, etc.) | Editing `config.toml` or saving from the Admin tab immediately moves HTTP listeners, re-announces over SSDP/mDNS, swaps authentication, or starts/stops file monitors in place. |
| **Next Start** | `scan_on_startup`, `vacuum_on_startup` | These settings describe startup routines and have nothing to apply while running. Marked as **next start** in the UI. |
| **Restart Required** | `database.path`, `database.cache_mb` | The SQLite index database cannot be reopened underneath a running server. The Admin tab marks these and provides a restart button. |

### Dynamic Listener Relocation

Changing `server.port` or `server.interface` moves the listener while the server runs. The new address is bound before the old one is released; if the target port is already in use, the server stays safely on the existing port with an error rather than going offline. In-progress streaming connections to renderers are given a short grace period and then transitioned.

---

## Configuration Options

### `[server]`

General server identification and binding.

```toml
[server]
port = 8080               # HTTP server port
interface = "0.0.0.0"     # Network interface to bind (0.0.0.0 for all interfaces)
name = "VuIO Media Server" # DLNA & AirPlay friendly name
uuid = ""                 # Device UUID (auto-generated if empty)
ip = ""                   # Specific IP for DLNA announcements (optional, overrides auto-detection)
root_container = "standard" # What clients see at the root: "standard" or "folders"
```

`root_container` sets the first screen a TV or player shows when it opens the server:

- `"standard"` (the default): Video, Music, Pictures and Radio, each showing only its own
  kind of media.
- `"folders"`: your `[[media.directories]]` themselves, holding every kind of media
  together, like MiniDLNA's `root_container=B`. With several directories each one is a
  folder at the root; with a single directory its contents are shown right away. Radio
  stations are not files in a folder, so this layout does not show them.

It applies live, from the file or the Admin tab. In Docker, set `VUIO_ROOT_CONTAINER`.

### `[network]`

Discovery protocols and LAN advertisement.

```toml
[network]
interface_selection = "Auto" # "Auto", "All", or a specific interface name or address (e.g. "eth0")
announce_interval_seconds = 30 # SSDP announcement interval
mdns_enabled = true       # Also advertise over Bonjour / DNS-SD alongside SSDP
multicast_ttl = 4         # Multicast time-to-live
upnp_callback_allowed_networks = [] # Extra CIDRs allowed as UPnP event callbacks
```

`interface_selection` chooses the interfaces SSDP joins the discovery group on and
announces from, and each announcement names that interface's own address. `Auto` uses
the primary interface, which is what a machine with one network wants; `All` covers
every interface that is up and can carry multicast, which is what a host with a second
NIC or a container bridge beside the LAN needs for the televisions on both to find the
server. An explicitly configured `server.ip` (or `VUIO_IP`) still wins over the
per-interface address, since that is what a host-networked container relies on.

### `[web_ui]`

Modern Svelte web client listener.

```toml
[web_ui]
enabled = true            # Serve the Svelte web interface (default: true)
port = 8090               # Listener port for web UI (must differ from server.port)
```

### Metadata Provider API Keys

The metadata fetch is part of builds with the web interface (`--features vuio-core/web-ui`), which is where what it fetches is shown. The default build, the release binaries and the Docker image never contact a metadata provider.

Metadata providers that require an account (TheMovieDB, OMDb, etc.) read their API keys from the environment or `.env` file:

```bash
# In .env or shell environment:
VUIO_TMDB_API_KEY="your_themoviedb_api_key"
VUIO_OMDB_API_KEY="your_omdb_api_key"
```

A key can also be configured per-server from the **MediaInfo** tab in either web interface, which takes precedence. Providers without keys are gracefully skipped.

### `[media]`

Library indexing and playback settings.

```toml
[media]
scan_on_startup = true     # Scan directories on initial startup
watch_for_changes = true   # Enable real-time file system monitoring
cleanup_deleted_files = true # Auto-remove missing files from the database
autoplay_enabled = true    # Let renderers continue to next item in folder automatically
scan_playlists = true      # Discover and import M3U/M3U8 and PLS playlists
unavailable_root_grace_hours = 168 # Hours an offline library root keeps its indexed content; 0 keeps it forever (default: 7 days)
supported_extensions = ["mp4", "mkv", "avi", "mov", "mp3", "flac", "wav", "m4a", "jpg", "png"]
```

### `[[media_directories]]`

Configured library roots. Multiple directory blocks can be specified.

```toml
[[media_directories]]
path = "/path/to/movies"
recursive = true
validation_mode = "Warn"   # "Strict" (fail if missing), "Warn" (log warning), "Skip" (ignore)
exclude_patterns = ["*.tmp", ".*", "Thumbs.db"]
case_sensitive = false     # Omit to auto-detect filesystem behavior
```

### `[database]`

SQLite embedded database configuration.

```toml
[database]
path = "./config/database/media.db" # Database file location
vacuum_on_startup = false  # Compact SQLite database on startup
backup_enabled = false     # Enable automatic daily and shutdown backups
cache_mb = 128             # Megabytes of database index cached in memory
```

#### Default Database Paths by Platform

| Platform | Default Path |
|---|---|
| **Windows** | `[exe dir]\config\database\media.db` |
| **Linux** | `~/.local/share/vuio/media.db` (or `/var/lib/vuio/media.db` via systemd) |
| **macOS** | `~/Library/Application Support/vuio/media.db` |
| **Docker** | `/data/vuio.db` (or `VUIO_DB_PATH`) |

### `[management]`

Administrative security and access control.

```toml
[management]
enabled = false            # Require admin token for dashboard and management APIs
token_file = "admin.token" # File path to read admin token from
session_ttl_hours = 12     # Browser authentication session lifetime
allowed_networks = []      # Allowed CIDR blocks (empty restricts to private/loopback)
```

### `[transcode]`

Sound for renderers that cannot decode AC-3, Dolby Digital Plus or DTS. Those
codecs are licensed, and a television sold without the licence plays the picture
and nothing else.

When this is on, an item whose audio is one of the three is listed **twice** in
the browse response — the file as stored, and an alternative the renderer can
decode. Both are offered and the renderer picks. A renderer that was already
fine is unaffected.

What the alternative is depends on what the item is:

| Item | Alternative | Seeking |
| --- | --- | --- |
| A standalone `.ac3`/`.eac3`/`.dts` file, or an album track | `/media/{id}/transcode/audio.wav` (or `audio.aac`) | Byte ranges for LPCM; none for AAC |
| A film — `Movie.mkv` with an AC-3 or DTS track | `/media/{id}/transcode/video.mp4` | By time, via `TimeSeekRange.dlna.org` |

The film case is the common one, and the one worth understanding. The picture is
**copied through untouched** — nothing re-encodes video, which is what keeps the
CPU cost proportional to the soundtrack and the image bit-identical to the
source. Only the audio track is decoded and re-encoded, as AAC, into a fragmented
MP4 streamed as it is produced.

That resource carries no `Content-Length`, because its length cannot be known
before it exists, so it declares `DLNA.ORG_OP=01`: **byte seeking no, time
seeking yes**. A renderer scrubs it by sending `TimeSeekRange.dlna.org: npt=…`,
which VuIO answers with a fresh stream starting at the keyframe at or before the
requested moment. That mechanism does not depend on the audio codec at all, so a
film whose soundtrack had to be re-encoded scrubs exactly like one whose
soundtrack the television could already play.

A film is only offered the alternative when its picture can be copied — that is,
when the video track is H.264 or HEVC. One with, say, a VP9 or MPEG-2 picture is
left with its single original resource rather than being pointed at a URL that
would answer `404`.

In the browser, the same decoding happens inside the built-in player: an MKV's
AC-3 or DTS track now appears as a selectable audio rendition in the HLS
playlist instead of being dropped, which is what used to make a film play
silently in a tab.

```toml
[transcode]
enabled = true         # Offer the decoded alternative
audio_format = "ac3"   # "ac3", "aac" or "lpcm"
prefer = "original"    # Which resource is listed first: "original" or "transcoded"
max_concurrent = 2     # Simultaneous decodes; further requests are refused, not queued
```

| Key | Effect |
| --- | --- |
| `enabled` | Live. Off leaves the browse response exactly as it was. |
| `audio_format` | `ac3` is Dolby Digital, which is what the televisions this feature exists for were built to decode, and the only setting that keeps a film's surround channels. It is constant-bitrate, so an audio item still carries an exact `Content-Length` and real byte ranges. `aac` is about a third of the bitrate and folded down to stereo in every case, at the price of a lossy re-encode, no `Content-Length` and no scrubbing. `lpcm` is uncompressed and seekable, costs about 1.5 Mbps, and applies to audio items only. |
| `prefer` | Some renderers take the first resource without checking whether they can decode it. The default keeps the original first, which cannot make anything worse. Switch to `transcoded` if a set still plays silently. |
| `max_concurrent` | Decoding is the only CPU-bound work this server does. Past this ceiling a request gets `503` with `Retry-After` rather than joining a queue that would starve the streams already playing. The browser's HLS renditions draw on the same ceiling, so one number bounds the machine rather than one per delivery path. |

`audio_format` decides two different things. For an audio item it is the whole
answer: the file is decoded and delivered as `ac3`, `aac` or `lpcm`, in stereo,
because a renderer that needed the decode is not one with a surround set behind
it.

For a film it decides only what the *soundtrack* becomes; the picture is copied
through untouched either way. A film going to a television goes as a transport
stream, and there the soundtrack keeps the layout the film declared — a DTS 5.1
track becomes AC-3 5.1 at 640 kbps, a 2.0 track becomes AC-3 2.0 at 192. `lpcm`
is not among a soundtrack's options, since it shares the stream with the
picture and PCM at 1.5 Mbps a channel will not fit, so a film left on `lpcm`
falls back to `ac3`. A film going to the browser player is fragmented MP4 with
an AAC track regardless of this setting, because no browser decodes AC-3.

Environment variables: `VUIO_TRANSCODE_ENABLED`, `VUIO_TRANSCODE_AUDIO_FORMAT`,
`VUIO_TRANSCODE_PREFER`, `VUIO_TRANSCODE_MAX_CONCURRENT`.

The section is read in every build, including one compiled without the decoders,
so a config file moved between builds is never rejected by the leaner one. A
build without them simply never advertises the alternative — see the feature
table in `crates/vuio-core/README.md`.

---

## Related Documentation

- [Security & Authentication Guide](security.md)
- [Docker Configuration & Environment Variables](docker.md)
- [API Reference](api.md)
