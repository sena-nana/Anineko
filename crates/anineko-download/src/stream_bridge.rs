//! Local HTTP/1.1 Byte-Range sequential streaming bridge (`127.0.0.1:0`) and
//! `PieceScheduler` tracking container header/trailer pins + 48 MiB lookahead window.

use crate::DownloadError;
use crate::torrent::TorrentStreamTarget;
use anineko_core::{DownloadId, PieceState};
use librqbit::ManagedTorrent;
use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::net::SocketAddr;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncSeek, AsyncSeekExt, AsyncWriteExt, BufReader,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// Default sequential lookahead window ahead of the active playback offset (48 MiB).
pub const DEFAULT_LOOKAHEAD_BYTES: u64 = 48 * 1024 * 1024;
/// Default container header pin size (4 MiB for MKV EBML/Tracks/SeekHead or MP4 `moov`).
pub const DEFAULT_HEADER_PIN_BYTES: u64 = 4 * 1024 * 1024;
/// Default container trailer pin size (4 MiB for MKV Cues or trailing MP4 `moov`).
pub const DEFAULT_TRAILER_PIN_BYTES: u64 = 4 * 1024 * 1024;

const STREAM_CHUNK_SIZE: usize = 64 * 1024;

/// Computed piece ranges for container metadata pins and active playback lookahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamWindowPlan {
    pub playhead_offset: u64,
    pub header_pieces: Range<u32>,
    pub trailer_pieces: Range<u32>,
    pub lookahead_pieces: Range<u32>,
    /// Deduplicated ordered list of pieces in strict priority order:
    /// container header -> container trailer -> sequential lookahead from playhead.
    pub priority_pieces: Vec<u32>,
}

/// Sequential BitTorrent piece scheduler for instant playback start and rapid `libmpv` seeks.
#[derive(Debug, Clone)]
pub struct PieceScheduler {
    file_offset_in_torrent: u64,
    file_len: u64,
    piece_length: u32,
    total_pieces: u32,
    playhead_offset: u64,
    lookahead_bytes: u64,
    header_pin_bytes: u64,
    trailer_pin_bytes: u64,
}

impl PieceScheduler {
    /// Creates a scheduler for a single file inside a torrent with default 48 MiB lookahead
    /// and 4 MiB header/trailer container metadata pins.
    #[must_use]
    pub fn new(
        file_offset_in_torrent: u64,
        file_len: u64,
        piece_length: u32,
        total_pieces: u32,
    ) -> Self {
        Self {
            file_offset_in_torrent,
            file_len,
            piece_length,
            total_pieces,
            playhead_offset: 0,
            lookahead_bytes: DEFAULT_LOOKAHEAD_BYTES,
            header_pin_bytes: DEFAULT_HEADER_PIN_BYTES,
            trailer_pin_bytes: DEFAULT_TRAILER_PIN_BYTES,
        }
    }

    /// Overrides lookahead and metadata pin sizes (useful for custom buffering profiles and tests).
    #[must_use]
    pub const fn with_window_sizes(
        mut self,
        lookahead_bytes: u64,
        header_pin_bytes: u64,
        trailer_pin_bytes: u64,
    ) -> Self {
        self.lookahead_bytes = lookahead_bytes;
        self.header_pin_bytes = header_pin_bytes;
        self.trailer_pin_bytes = trailer_pin_bytes;
        self
    }

    /// Current playback byte offset within the file.
    #[must_use]
    pub const fn playhead_offset(&self) -> u64 {
        self.playhead_offset
    }

    /// Updates the playhead offset when `libmpv` issues a new HTTP `Range` request and returns
    /// the refreshed [`StreamWindowPlan`].
    pub fn on_seek(&mut self, byte_offset: u64) -> StreamWindowPlan {
        self.playhead_offset = byte_offset.min(self.file_len);
        self.current_plan()
    }

    /// Computes the current header, trailer, and lookahead piece windows.
    #[must_use]
    pub fn current_plan(&self) -> StreamWindowPlan {
        if self.file_len == 0 || self.piece_length == 0 || self.total_pieces == 0 {
            return StreamWindowPlan {
                playhead_offset: self.playhead_offset,
                header_pieces: 0..0,
                trailer_pieces: 0..0,
                lookahead_pieces: 0..0,
                priority_pieces: Vec::new(),
            };
        }

        let file_start = self.file_offset_in_torrent;
        let file_end = file_start.saturating_add(self.file_len);

        let header_end = file_start
            .saturating_add(self.header_pin_bytes)
            .min(file_end);
        let header_pieces = self.bytes_to_pieces(file_start, header_end);

        let trailer_start = file_end
            .saturating_sub(self.trailer_pin_bytes)
            .max(file_start);
        let trailer_pieces = self.bytes_to_pieces(trailer_start, file_end);

        let playhead_abs = file_start
            .saturating_add(self.playhead_offset)
            .min(file_end);
        let lookahead_end = playhead_abs
            .saturating_add(self.lookahead_bytes)
            .min(file_end);
        let lookahead_pieces = self.bytes_to_pieces(playhead_abs, lookahead_end);

        let mut seen = HashSet::new();
        let mut priority_pieces = Vec::new();

        for range in [&header_pieces, &trailer_pieces, &lookahead_pieces] {
            for piece in range.clone() {
                if seen.insert(piece) {
                    priority_pieces.push(piece);
                }
            }
        }

        StreamWindowPlan {
            playhead_offset: self.playhead_offset,
            header_pieces,
            trailer_pieces,
            lookahead_pieces,
            priority_pieces,
        }
    }

    /// Highlights active streaming window pieces on a torrent's `Vec<PieceState>` slice
    /// without overwriting pieces that are already [`PieceState::Downloaded`].
    pub fn apply_to_piece_states(&self, states: &mut [PieceState]) {
        let plan = self.current_plan();
        for piece in plan.priority_pieces {
            if let Some(slot) = states.get_mut(piece as usize)
                && *slot != PieceState::Downloaded
            {
                *slot = PieceState::StreamWindow;
            }
        }
    }

    fn bytes_to_pieces(&self, abs_start: u64, abs_end: u64) -> Range<u32> {
        if abs_start >= abs_end || self.piece_length == 0 || self.total_pieces == 0 {
            return 0..0;
        }
        let pl = u64::from(self.piece_length);
        let start = ((abs_start / pl) as u32).min(self.total_pieces);
        let end = (abs_end.div_ceil(pl) as u32).min(self.total_pieces);
        start..end
    }
}

/// Backing reader registered with [`LocalStreamBridge`].
#[derive(Clone)]
pub enum StreamBacking {
    /// Local file on disk (completed torrent file, HTTP/HLS download, or local test fixture).
    LocalFile {
        path: PathBuf,
        file_len: u64,
        file_name: String,
    },
    /// Live `librqbit` torrent file streamed sequentially via `ManagedTorrent::stream`.
    TorrentFile {
        handle: Arc<ManagedTorrent>,
        file_idx: usize,
        file_len: u64,
        file_name: String,
    },
}

impl StreamBacking {
    #[must_use]
    pub fn file_len(&self) -> u64 {
        match self {
            Self::LocalFile { file_len, .. } | Self::TorrentFile { file_len, .. } => *file_len,
        }
    }

    #[must_use]
    pub fn file_name(&self) -> &str {
        match self {
            Self::LocalFile { file_name, .. } | Self::TorrentFile { file_name, .. } => file_name,
        }
    }
}

#[derive(Clone)]
struct RegisteredStream {
    backing: StreamBacking,
    scheduler: Arc<RwLock<PieceScheduler>>,
}

type StreamMap = HashMap<(DownloadId, usize), RegisteredStream>;

/// Local HTTP/1.1 Byte-Range streaming server bound to `127.0.0.1:0` for `libmpv` playback.
pub struct LocalStreamBridge {
    addr: SocketAddr,
    streams: Arc<RwLock<StreamMap>>,
    shutdown_tx: watch::Sender<bool>,
}

impl LocalStreamBridge {
    /// Starts the local HTTP Range server on an ephemeral loopback port (`127.0.0.1:0`).
    pub async fn start() -> Result<Self, DownloadError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let streams: Arc<RwLock<StreamMap>> = Arc::new(RwLock::new(HashMap::new()));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let streams_bg = Arc::clone(&streams);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accept = listener.accept() => {
                        match accept {
                            Ok((socket, _peer)) => {
                                let map = Arc::clone(&streams_bg);
                                tokio::spawn(async move {
                                    let _ = handle_connection(socket, map).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        Ok(Self {
            addr,
            streams,
            shutdown_tx,
        })
    }

    /// Loopback socket address the bridge is bound to.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Base HTTP URL (`http://127.0.0.1:<port>`).
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Builds the playback URL (`http://127.0.0.1:<port>/stream/{task_id}/{file_idx}`).
    #[must_use]
    pub fn stream_url(&self, task_id: &DownloadId, file_idx: usize) -> String {
        format!(
            "{}/stream/{}/{}",
            self.base_url(),
            task_id.as_str(),
            file_idx
        )
    }

    /// Registers a local file for HTTP Byte-Range streaming and returns `(stream_url, scheduler)`.
    pub fn register_local_file(
        &self,
        task_id: DownloadId,
        file_idx: usize,
        path: PathBuf,
        file_len: u64,
        piece_length: u32,
    ) -> (String, Arc<RwLock<PieceScheduler>>) {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "video.mkv".to_owned());
        let pl = piece_length.max(16 * 1024);
        let total_pieces = if file_len == 0 {
            0
        } else {
            file_len.div_ceil(u64::from(pl)) as u32
        };
        let scheduler = Arc::new(RwLock::new(PieceScheduler::new(
            0,
            file_len,
            pl,
            total_pieces,
        )));
        let url = self.stream_url(&task_id, file_idx);

        if let Ok(mut guard) = self.streams.write() {
            guard.insert(
                (task_id, file_idx),
                RegisteredStream {
                    backing: StreamBacking::LocalFile {
                        path,
                        file_len,
                        file_name,
                    },
                    scheduler: Arc::clone(&scheduler),
                },
            );
        }

        (url, scheduler)
    }

    /// Registers a live `librqbit` torrent file for HTTP Byte-Range streaming.
    pub fn register_torrent_file(
        &self,
        task_id: DownloadId,
        target: TorrentStreamTarget,
    ) -> (String, Arc<RwLock<PieceScheduler>>) {
        let scheduler = Arc::new(RwLock::new(PieceScheduler::new(
            target.file_offset_in_torrent,
            target.file_len,
            target.piece_length,
            target.total_pieces,
        )));
        let url = self.stream_url(&task_id, target.file_idx);

        if let Ok(mut guard) = self.streams.write() {
            guard.insert(
                (task_id, target.file_idx),
                RegisteredStream {
                    backing: StreamBacking::TorrentFile {
                        handle: target.handle,
                        file_idx: target.file_idx,
                        file_len: target.file_len,
                        file_name: target.file_name,
                    },
                    scheduler: Arc::clone(&scheduler),
                },
            );
        }

        (url, scheduler)
    }

    /// Returns the live [`PieceScheduler`] handle for a registered stream, if any.
    #[must_use]
    pub fn scheduler_for(
        &self,
        task_id: &DownloadId,
        file_idx: usize,
    ) -> Option<Arc<RwLock<PieceScheduler>>> {
        self.streams
            .read()
            .ok()?
            .get(&(task_id.clone(), file_idx))
            .map(|r| Arc::clone(&r.scheduler))
    }

    /// Unregisters all streams belonging to `task_id`.
    pub fn unregister_task(&self, task_id: &DownloadId) {
        if let Ok(mut guard) = self.streams.write() {
            guard.retain(|(id, _), _| id != task_id);
        }
    }

    /// Signals the background listener loop to stop accepting new connections.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

impl Drop for LocalStreamBridge {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Parsed single byte range (`start..=end`, inclusive) per RFC 7233.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    #[must_use]
    pub const fn len(self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end < self.start
    }
}

/// Error returned when an HTTP `Range` header is malformed or unsatisfiable (HTTP `416`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidByteRange;

/// Parses an HTTP `Range: bytes=...` header value against a resource of size `total_len`.
///
/// Returns `Ok(Some(ByteRange))` for a valid range, `Ok(None)` if not a byte range,
/// or `Err(InvalidByteRange)` for an unsatisfiable / malformed range (HTTP `416`).
pub fn parse_byte_range(
    header_value: &str,
    total_len: u64,
) -> Result<Option<ByteRange>, InvalidByteRange> {
    let trimmed = header_value.trim();
    let Some(spec) = trimmed
        .strip_prefix("bytes=")
        .or_else(|| trimmed.strip_prefix("BYTES="))
    else {
        return Ok(None);
    };

    // Only single byte range is needed for media players; take first range spec.
    let first = spec.split(',').next().unwrap_or("").trim();
    let Some((start_str, end_str)) = first.split_once('-') else {
        return Err(InvalidByteRange);
    };

    if total_len == 0 {
        return Err(InvalidByteRange);
    }

    let last_byte = total_len - 1;
    let start_str = start_str.trim();
    let end_str = end_str.trim();

    if start_str.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_str.parse().map_err(|_| InvalidByteRange)?;
        if suffix == 0 {
            return Err(InvalidByteRange);
        }
        let start = total_len.saturating_sub(suffix);
        return Ok(Some(ByteRange {
            start,
            end: last_byte,
        }));
    }

    let start: u64 = start_str.parse().map_err(|_| InvalidByteRange)?;
    if start >= total_len {
        return Err(InvalidByteRange);
    }

    let end = if end_str.is_empty() {
        last_byte
    } else {
        let parsed_end: u64 = end_str.parse().map_err(|_| InvalidByteRange)?;
        if parsed_end < start {
            return Err(InvalidByteRange);
        }
        parsed_end.min(last_byte)
    };

    Ok(Some(ByteRange { start, end }))
}

fn content_type_for_filename(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".mkv") {
        "video/x-matroska"
    } else if lower.ends_with(".mp4") || lower.ends_with(".m4v") {
        "video/mp4"
    } else if lower.ends_with(".webm") {
        "video/webm"
    } else if lower.ends_with(".ts") || lower.ends_with(".m2ts") {
        "video/mp2t"
    } else if lower.ends_with(".avi") {
        "video/x-msvideo"
    } else {
        "application/octet-stream"
    }
}

async fn handle_connection(
    socket: TcpStream,
    streams: Arc<RwLock<StreamMap>>,
) -> Result<(), std::io::Error> {
    let (read_half, mut write_half) = socket.into_split();
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("");

    let mut range_header: Option<String> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("range")
        {
            range_header = Some(value.trim().to_owned());
        }
    }

    if method != "GET" && method != "HEAD" {
        write_simple_response(
            &mut write_half,
            "405 Method Not Allowed",
            "Method Not Allowed",
        )
        .await?;
        return Ok(());
    }

    let path_only = raw_path.split('?').next().unwrap_or(raw_path);
    let Some((task_id, file_idx)) = parse_stream_route(path_only) else {
        write_simple_response(&mut write_half, "404 Not Found", "Not Found").await?;
        return Ok(());
    };

    let registered = streams
        .read()
        .ok()
        .and_then(|g| g.get(&(task_id, file_idx)).cloned());

    let Some(registered) = registered else {
        write_simple_response(&mut write_half, "404 Not Found", "Stream Not Found").await?;
        return Ok(());
    };

    let total_len = registered.backing.file_len();
    let mime = content_type_for_filename(registered.backing.file_name());

    let (status_line, byte_range, content_range_hdr) = match range_header.as_deref() {
        Some(raw) => match parse_byte_range(raw, total_len) {
            Ok(Some(range)) => (
                "206 Partial Content",
                range,
                Some(format!(
                    "Content-Range: bytes {}-{}/{}\r\n",
                    range.start, range.end, total_len
                )),
            ),
            Ok(None) => (
                "200 OK",
                ByteRange {
                    start: 0,
                    end: total_len.saturating_sub(1),
                },
                None,
            ),
            Err(InvalidByteRange) => {
                let resp = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total_len}\r\nAccept-Ranges: bytes\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                write_half.write_all(resp.as_bytes()).await?;
                write_half.flush().await?;
                return Ok(());
            }
        },
        None => (
            "200 OK",
            ByteRange {
                start: 0,
                end: total_len.saturating_sub(1),
            },
            None,
        ),
    };

    // Update the sequential PieceScheduler immediately on every Range request / seek.
    if let Ok(mut sched) = registered.scheduler.write() {
        let _ = sched.on_seek(byte_range.start);
    }

    let content_len = if total_len == 0 { 0 } else { byte_range.len() };
    let mut header_buf = format!(
        "HTTP/1.1 {status_line}\r\n\
         Content-Type: {mime}\r\n\
         Accept-Ranges: bytes\r\n\
         Content-Length: {content_len}\r\n"
    );
    if let Some(cr) = content_range_hdr {
        header_buf.push_str(&cr);
    }
    header_buf.push_str("Connection: close\r\n\r\n");

    write_half.write_all(header_buf.as_bytes()).await?;

    if method == "HEAD" || content_len == 0 {
        write_half.flush().await?;
        return Ok(());
    }

    match registered.backing {
        StreamBacking::LocalFile { path, .. } => {
            let mut file = tokio::fs::File::open(&path).await?;
            stream_reader_range(&mut file, &mut write_half, byte_range.start, content_len).await?;
        }
        StreamBacking::TorrentFile {
            handle, file_idx, ..
        } => {
            let mut stream = handle
                .stream(file_idx)
                .await
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            stream_reader_range(&mut stream, &mut write_half, byte_range.start, content_len)
                .await?;
        }
    }

    write_half.flush().await?;
    Ok(())
}

async fn stream_reader_range<R, W>(
    reader: &mut R,
    writer: &mut W,
    start: u64,
    mut remaining: u64,
) -> Result<(), std::io::Error>
where
    R: AsyncRead + AsyncSeek + Unpin,
    W: AsyncWriteExt + Unpin,
{
    reader.seek(SeekFrom::Start(start)).await?;
    let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..to_read]).await?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).await?;
        remaining -= n as u64;
    }
    Ok(())
}

async fn write_simple_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: &str,
    body: &str,
) -> Result<(), std::io::Error> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    writer.write_all(resp.as_bytes()).await?;
    writer.flush().await
}

fn parse_stream_route(path: &str) -> Option<(DownloadId, usize)> {
    let rest = path.strip_prefix("/stream/")?;
    let (task_id, file_idx_str) = rest.split_once('/')?;
    if task_id.is_empty() || file_idx_str.contains('/') {
        return None;
    }
    let file_idx: usize = file_idx_str.parse().ok()?;
    Some((DownloadId::new(task_id), file_idx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn piece_scheduler_pins_header_trailer_and_shifts_48mib_window_on_seek() {
        // 512 MiB file starting at torrent offset 10 MiB, piece length 1 MiB, total 600 pieces.
        let mib = 1024 * 1024u64;
        let mut scheduler = PieceScheduler::new(10 * mib, 512 * mib, mib as u32, 600);

        let initial = scheduler.current_plan();
        // Header: 10..14 MiB -> pieces 10..14
        assert_eq!(initial.header_pieces, 10..14);
        // Trailer: 518..522 MiB -> pieces 518..522
        assert_eq!(initial.trailer_pieces, 518..522);
        // Initial lookahead: 10..58 MiB -> pieces 10..58
        assert_eq!(initial.lookahead_pieces, 10..58);

        // Seek to 200 MiB inside the file (torrent offset 210 MiB).
        let after_seek = scheduler.on_seek(200 * mib);
        assert_eq!(after_seek.playhead_offset, 200 * mib);
        // Header and trailer stay pinned.
        assert_eq!(after_seek.header_pieces, 10..14);
        assert_eq!(after_seek.trailer_pieces, 518..522);
        // Lookahead shifts to 210..258 MiB (48 MiB sliding window).
        assert_eq!(after_seek.lookahead_pieces, 210..258);

        // Apply to piece map: already-downloaded pieces must stay Downloaded.
        let mut states = vec![PieceState::Missing; 600];
        states[10] = PieceState::Downloaded;
        states[210] = PieceState::Downloaded;
        scheduler.apply_to_piece_states(&mut states);

        assert_eq!(states[10], PieceState::Downloaded);
        assert_eq!(states[11], PieceState::StreamWindow);
        assert_eq!(states[210], PieceState::Downloaded);
        assert_eq!(states[211], PieceState::StreamWindow);
        assert_eq!(states[257], PieceState::StreamWindow);
        assert_eq!(states[258], PieceState::Missing);
        assert_eq!(states[518], PieceState::StreamWindow);
        assert_eq!(states[521], PieceState::StreamWindow);
    }

    #[test]
    fn parses_rfc7233_byte_ranges() {
        assert_eq!(
            parse_byte_range("bytes=0-99", 1000),
            Ok(Some(ByteRange { start: 0, end: 99 }))
        );
        assert_eq!(
            parse_byte_range("bytes=500-", 1000),
            Ok(Some(ByteRange {
                start: 500,
                end: 999
            }))
        );
        assert_eq!(
            parse_byte_range("bytes=-128", 1000),
            Ok(Some(ByteRange {
                start: 872,
                end: 999
            }))
        );
        assert_eq!(
            parse_byte_range("bytes=1000-1200", 1000),
            Err(InvalidByteRange)
        );
        assert_eq!(
            parse_byte_range("bytes=500-400", 1000),
            Err(InvalidByteRange)
        );
    }

    #[tokio::test]
    async fn local_http_range_bridge_serves_206_and_updates_piece_scheduler() {
        let bridge = LocalStreamBridge::start().await.expect("start bridge");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_file = std::env::temp_dir().join(format!(
            "anineko-stream-bridge-test-{}-{nanos}.mkv",
            std::process::id()
        ));
        let payload: Vec<u8> = (0..1024 * 256).map(|i| (i % 251) as u8).collect();
        tokio::fs::write(&temp_file, &payload)
            .await
            .expect("write temp video");

        let task_id = DownloadId::new("stream-task-1");
        let (url, scheduler) = bridge.register_local_file(
            task_id.clone(),
            0,
            temp_file.clone(),
            payload.len() as u64,
            16 * 1024,
        );
        assert!(url.ends_with("/stream/stream-task-1/0"));

        // Perform a real HTTP Range request using a raw TCP client to inspect exact 206 headers + body.
        let addr = bridge.local_addr();
        let mut conn = TcpStream::connect(addr).await.expect("connect bridge");
        let req = "GET /stream/stream-task-1/0 HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=65536-69631\r\n\r\n";
        conn.write_all(req.as_bytes()).await.expect("send request");

        let mut response = Vec::new();
        conn.read_to_end(&mut response)
            .await
            .expect("read response");

        let split_pos = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header/body separator");
        let headers = String::from_utf8_lossy(&response[..split_pos]);
        let body = &response[split_pos + 4..];

        assert!(headers.starts_with("HTTP/1.1 206 Partial Content\r\n"));
        assert!(headers.contains("Accept-Ranges: bytes"));
        assert!(headers.contains("Content-Type: video/x-matroska"));
        assert!(headers.contains("Content-Range: bytes 65536-69631/262144"));
        assert!(headers.contains("Content-Length: 4096"));
        assert_eq!(body, &payload[65536..=69631]);

        // Verify PieceScheduler playhead moved to the Range seek offset (65536).
        let playhead = scheduler.read().expect("read scheduler").playhead_offset();
        assert_eq!(playhead, 65536);

        // Verify invalid range returns 416 Range Not Satisfiable.
        let mut conn416 = TcpStream::connect(addr).await.expect("connect 416");
        conn416
            .write_all(
                b"GET /stream/stream-task-1/0 HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=999999-\r\n\r\n",
            )
            .await
            .expect("send 416");
        let mut resp416 = String::new();
        conn416
            .read_to_string(&mut resp416)
            .await
            .expect("read 416");
        assert!(resp416.starts_with("HTTP/1.1 416 Range Not Satisfiable"));

        bridge.shutdown();
        let _ = tokio::fs::remove_file(&temp_file).await;
    }
}
