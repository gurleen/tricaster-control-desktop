//! Low-frame-rate pictures of TriCaster video sources.
//!
//! Uses the WebSocket LivePanel does (`/v1/video_notifications`), which pushes
//! a JPEG when the picture changes. If that socket can't be opened it fetches
//! stills from `/v1/image` and tries the socket again every ten seconds.

use std::time::Duration;

use futures_util::StreamExt as _;
use image::RgbaImage;
use tokio::time::{Instant, sleep_until};
use tokio_tungstenite::tungstenite::{Bytes, Message};

use super::{
    Endpoint,
    connection::{TaskGuard, Throttle, spawn},
};

const SOCKET_RETRY: Duration = Duration::from_secs(10);
const RECONNECT: Duration = Duration::from_secs(1);
const QUALITY: &str = "60";
/// Larger pictures than this are refused rather than decoded.
const MAX_SIDE: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Request {
    pub source: String,
    /// Most frames shown per second; never 0.
    pub fps: u32,
    /// Size to ask for. The TriCaster doesn't always honour it.
    pub size: (u32, u32),
}

impl Request {
    fn interval(&self) -> Duration {
        Duration::from_secs(1) / self.fps.max(1)
    }
}

#[derive(Debug)]
pub enum Update {
    /// The socket is open.
    Live,
    /// Showing stills because the socket is unavailable.
    Stills,
    Failed,
    Frame(RgbaImage),
}

pub fn watch(endpoint: Endpoint, request: Request) -> (TaskGuard, async_channel::Receiver<Update>) {
    let (tx, rx) = async_channel::bounded(2);
    let task = spawn(async move {
        // Errors mean the receiver is gone.
        loop {
            match run_socket(&endpoint, &request, &tx).await {
                Ok(true) => tokio::time::sleep(RECONNECT).await,
                Ok(false) if run_stills(&endpoint, &request, &tx).await.is_err() => return,
                Ok(false) => {}
                Err(_) => return,
            }
        }
    });
    (task, rx)
}

type Sender = async_channel::Sender<Update>;
type Closed = async_channel::SendError<Update>;

/// Returns whether the socket ever opened.
async fn run_socket(endpoint: &Endpoint, req: &Request, tx: &Sender) -> Result<bool, Closed> {
    let (x, y) = (req.size.0.to_string(), req.size.1.to_string());
    let params = [
        ("name", req.source.as_str()),
        ("xres", &x),
        ("yres", &y),
        ("q", QUALITY),
    ];
    let Ok(mut ws) = endpoint.socket("/v1/video_notifications", &params).await else {
        return Ok(false);
    };
    tx.send(Update::Live).await?;
    let mut throttle = Throttle::new(req.interval());
    // Between updates only the newest picture is kept.
    let mut newest: Option<Bytes> = None;
    loop {
        tokio::select! {
            message = ws.next() => match message {
                Some(Ok(Message::Binary(data))) => newest = Some(data),
                Some(Ok(_)) => {}
                _ => return Ok(true),
            },
            () = sleep_until(throttle.ready_at()), if newest.is_some() => {
                throttle.mark();
                if let Some(frame) = decode(newest.take().unwrap_or_default().into(), None).await {
                    tx.send(Update::Frame(frame)).await?;
                }
            }
        }
    }
}

async fn run_stills(endpoint: &Endpoint, req: &Request, tx: &Sender) -> Result<(), Closed> {
    let until = Instant::now() + SOCKET_RETRY;
    while Instant::now() < until {
        let next = Instant::now() + req.interval();
        let frame = match endpoint.bytes("/v1/image", &[("name", &req.source)]).await {
            Ok(data) => decode(data, None).await,
            Err(_) => None,
        };
        match frame {
            Some(frame) => {
                tx.send(Update::Stills).await?;
                tx.send(Update::Frame(frame)).await?;
            }
            None => tx.send(Update::Failed).await?,
        }
        sleep_until(next).await;
    }
    Ok(())
}

/// Thumbnail of a media file, at most `size` pixels.
pub async fn thumbnail(endpoint: Endpoint, path: String, size: (u32, u32)) -> Option<RgbaImage> {
    let data = endpoint.bytes("/v1/icon", &[("filename", &path)]).await.ok()?;
    decode(data, Some(size)).await
}

async fn decode(data: Vec<u8>, shrink: Option<(u32, u32)>) -> Option<RgbaImage> {
    tokio::task::spawn_blocking(move || {
        // The TriCaster mislabels some images, so go by content.
        let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        reader.limits(limits);
        let image = reader.decode().ok()?;
        let image = match shrink {
            Some((w, h)) if image.width() > w || image.height() > h => image.thumbnail(w, h),
            _ => image,
        };
        Some(image.into_rgba8())
    })
    .await
    .ok()?
}
