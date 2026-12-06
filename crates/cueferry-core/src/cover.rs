//! The album cover of the playing track, as a small RGB image for the terminal.
//!
//! It is fetched from Spotify's image CDN with a plain HTTP client of its own: no `Authorization` header (the
//! [`ApiClient`](crate::api::ApiClient) must never be pointed at a CDN URL, because it attaches the token), no
//! redirects, a short timeout, and a cap on the body. The image is decoded and scaled down here, so the terminal side
//! needs no decoder and the reply fits one IPC frame (`COVER_PX` x `COVER_PX` x 3 bytes, base64).

use std::time::Duration;

/// The edge (pixels) the longer side of the image is scaled to. 96 x 96 x 3 bytes is 27 KiB, 37 KiB in base64.
pub const COVER_PX: u32 = 96;
/// The most bytes read from the CDN for one cover.
pub const MAX_BODY: usize = 512 * 1024;
/// The largest width or height a source image may claim; a bigger one is refused before it is decoded.
pub const MAX_SOURCE_PX: usize = 2000;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 3` bytes, row by row.
    pub rgb: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverError {
    /// Not a Spotify CDN cover URL (nothing was requested).
    BadUrl,
    /// The request failed or timed out.
    Network,
    /// The server answered with a status other than 200 (a redirect is not followed).
    Status,
    /// The body, or the claimed size of the image, is over the limit.
    TooLarge,
    /// Not a JPEG.
    NotJpeg,
    /// A JPEG that cannot be decoded.
    Decode,
}

/// Fetch and prepare the cover at `url`. Only `https://i.scdn.co/image/<id>` is accepted.
pub async fn fetch_cover(url: &str) -> Result<CoverImage, CoverError> {
    if !cueferry_proto::uri::valid_cover_url(url) {
        return Err(CoverError::BadUrl);
    }
    let client = cdn_client()?;
    let bytes = fetch_bytes(&client, url).await?;
    tokio::task::spawn_blocking(move || decode_cover(&bytes))
        .await
        .map_err(|_| CoverError::Decode)?
}

/// A client with no credentials of its own, no redirects, and a short timeout.
pub(crate) fn cdn_client() -> Result<reqwest::Client, CoverError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| CoverError::Network)
}

/// GET `url` and read at most `MAX_BODY` bytes, streaming (a missing `Content-Length` does not lift the limit).
pub(crate) async fn fetch_bytes(
    client: &reqwest::Client,
    url: &str,
) -> Result<Vec<u8>, CoverError> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|_| CoverError::Network)?;
    if resp.status() != reqwest::StatusCode::OK {
        return Err(CoverError::Status);
    }
    let is_jpeg = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("image/jpeg"));
    if !is_jpeg {
        return Err(CoverError::NotJpeg);
    }
    if resp.content_length().is_some_and(|n| n > MAX_BODY as u64) {
        return Err(CoverError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| CoverError::Network)? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(CoverError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The size of an image of `w` x `h` scaled so that its longer side is at most `COVER_PX` (never larger than it is).
fn fit(w: u32, h: u32) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= COVER_PX {
        return (w, h);
    }
    let scale = |v: u32| {
        ((u64::from(v) * u64::from(COVER_PX) + u64::from(longest) / 2) / u64::from(longest)).max(1)
            as u32
    };
    (scale(w), scale(h))
}

/// Decode a JPEG and scale it down (never up) so that its longer side is at most `COVER_PX`, keeping the aspect ratio.
/// The claimed size is checked before any pixel is decoded.
pub fn decode_cover(bytes: &[u8]) -> Result<CoverImage, CoverError> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err(CoverError::NotJpeg);
    }
    // Strict: a cut-off file is an error, not a half-grey cover.
    let options = zune_jpeg::zune_core::options::DecoderOptions::default().set_strict_mode(true);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| CoverError::Decode)?;
    let (w, h) = decoder.dimensions().ok_or(CoverError::Decode)?;
    if w == 0 || h == 0 || w > MAX_SOURCE_PX || h > MAX_SOURCE_PX {
        return Err(CoverError::TooLarge);
    }
    let pixels = decoder.decode().map_err(|_| CoverError::Decode)?;
    if pixels.len() != w * h * 3 {
        // Not three bytes per pixel (a grayscale or CMYK file): not a cover we show.
        return Err(CoverError::Decode);
    }
    let (tw, th) = fit(w as u32, h as u32);
    Ok(CoverImage {
        width: tw,
        height: th,
        rgb: scale_box(&pixels, w, h, tw as usize, th as usize),
    })
}

/// Average the source pixels that fall in each target pixel (a box filter), so a downscale does not alias.
fn scale_box(src: &[u8], sw: usize, sh: usize, tw: usize, th: usize) -> Vec<u8> {
    if (sw, sh) == (tw, th) {
        return src.to_vec();
    }
    let mut out = Vec::with_capacity(tw * th * 3);
    for ty in 0..th {
        let (y0, y1) = (ty * sh / th, ((ty + 1) * sh / th).max(ty * sh / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * sw / tw, ((tx + 1) * sw / tw).max(tx * sw / tw + 1));
            let mut sum = [0u64; 3];
            for y in y0..y1.min(sh) {
                for x in x0..x1.min(sw) {
                    let i = (y * sw + x) * 3;
                    for c in 0..3 {
                        sum[c] += u64::from(src[i + c]);
                    }
                }
            }
            let n = (((y1.min(sh) - y0) * (x1.min(sw) - x0)).max(1)) as u64;
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests;
