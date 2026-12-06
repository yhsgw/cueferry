use super::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SQUARE: &[u8] = include_bytes!("square_300.jpg");
const WIDE: &[u8] = include_bytes!("wide_300x150.jpg");
const CLAIMS_HUGE: &[u8] = include_bytes!("claims_3000.jpg");

#[test]
fn a_square_cover_is_scaled_down_to_the_cover_size_and_keeps_its_colors() {
    let img = decode_cover(SQUARE).unwrap();
    assert_eq!((img.width, img.height), (COVER_PX, COVER_PX));
    assert_eq!(img.rgb.len(), (COVER_PX * COVER_PX * 3) as usize);
    let px = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 3) as usize;
        [img.rgb[i], img.rgb[i + 1], img.rgb[i + 2]]
    };
    let left = px(5, 48);
    let right = px(90, 48);
    assert!(left[0] > 200 && left[2] < 60, "left is red: {left:?}");
    assert!(right[2] > 200 && right[0] < 60, "right is blue: {right:?}");
}

#[test]
fn the_aspect_ratio_is_kept() {
    let img = decode_cover(WIDE).unwrap();
    assert_eq!((img.width, img.height), (96, 48));
    assert_eq!(img.rgb.len(), 96 * 48 * 3);
}

#[test]
fn a_small_image_is_not_scaled_up() {
    // The 96 px result of the first image, scaled again, stays the same size: build a JPEG smaller than the limit by
    // checking the rule on the helper instead of a fixture.
    assert_eq!(fit(50, 40), (50, 40));
    assert_eq!(fit(96, 96), (96, 96));
    assert_eq!(fit(300, 150), (96, 48));
    assert_eq!(fit(150, 300), (48, 96));
    assert_eq!(fit(1, 2000), (1, 96));
}

#[test]
fn an_image_that_claims_a_huge_size_is_refused_before_it_is_decoded() {
    assert_eq!(decode_cover(CLAIMS_HUGE), Err(CoverError::TooLarge));
}

#[test]
fn what_is_not_a_jpeg_is_refused() {
    assert_eq!(decode_cover(b""), Err(CoverError::NotJpeg));
    assert_eq!(
        decode_cover(b"\x89PNG\r\n\x1a\n0000"),
        Err(CoverError::NotJpeg)
    );
    assert_eq!(decode_cover(b"<html>nope</html>"), Err(CoverError::NotJpeg));
    // A JPEG that is cut off cannot be decoded, and does not panic.
    assert!(decode_cover(&SQUARE[..SQUARE.len() / 3]).is_err());
}

#[tokio::test]
async fn a_bad_url_is_refused_before_anything_is_requested() {
    for bad in [
        "http://i.scdn.co/image/abcdefgh12",
        "https://example.com/image/abcdefgh12",
        "",
    ] {
        assert_eq!(fetch_cover(bad).await, Err(CoverError::BadUrl), "{bad:?}");
    }
}

fn jpeg_response(body: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "image/jpeg")
        .set_body_bytes(body.to_vec())
}

#[tokio::test]
async fn the_cdn_is_asked_without_any_credentials_and_the_bytes_come_back() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/image/abcdefgh12"))
        .respond_with(jpeg_response(SQUARE))
        .mount(&server)
        .await;
    let bytes = fetch_bytes(
        &cdn_client().unwrap(),
        &format!("{}/image/abcdefgh12", server.uri()),
    )
    .await
    .unwrap();
    assert_eq!(bytes, SQUARE);
    let seen = server.received_requests().await.unwrap();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].headers.get("authorization").is_none() && seen[0].headers.get("cookie").is_none(),
        "{:?}",
        seen[0].headers
    );
}

#[tokio::test]
async fn a_redirect_a_bad_status_or_a_wrong_type_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(path("/redir"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/elsewhere"))
        .mount(&server)
        .await;
    Mock::given(path("/missing"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(path("/html"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("x"),
        )
        .mount(&server)
        .await;
    let c = cdn_client().unwrap();
    let url = |p: &str| format!("{}{p}", server.uri());
    assert_eq!(
        fetch_bytes(&c, &url("/redir")).await,
        Err(CoverError::Status)
    );
    assert_eq!(
        fetch_bytes(&c, &url("/missing")).await,
        Err(CoverError::Status)
    );
    assert_eq!(
        fetch_bytes(&c, &url("/html")).await,
        Err(CoverError::NotJpeg)
    );
}

#[tokio::test]
async fn a_body_over_the_cap_is_refused_even_when_it_is_streamed() {
    let server = MockServer::start().await;
    Mock::given(path("/big"))
        .respond_with(jpeg_response(&vec![0u8; MAX_BODY + 1]))
        .mount(&server)
        .await;
    let r = fetch_bytes(&cdn_client().unwrap(), &format!("{}/big", server.uri())).await;
    assert_eq!(r, Err(CoverError::TooLarge));
}
