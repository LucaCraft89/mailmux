//! A user's own background picture and font for their theme:
//! `PUT /theme/{kind}` with the file, `GET` and `DELETE /theme/{kind}/{hash}`.
//! Which one a theme uses is in the preferences.

use std::io::Cursor;

use anyhow::Context;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder};
use mailmux_core::BlobHash;
use mailmux_store::blob::hash_raw;
use mailmux_store::theme_files;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::api::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::keys::theme_file_aad;
use crate::state::AppState;

/// Photos as phones take them; they are made smaller before they are kept.
pub const MAX_UPLOAD: usize = 25 << 20;
const MAX_FONT: usize = 8 << 20;
/// Longest side kept: sharp on large screens, a few hundred kB.
const MAX_SIDE: u32 = 2560;

/// One picture at a time: a large one takes a lot of memory.
static DECODING: Semaphore = Semaphore::const_new(1);

/// A small copy of a picture, or null if it cannot be read.
pub(crate) async fn thumbnail(bytes: Vec<u8>, side: u32) -> anyhow::Result<Option<Vec<u8>>> {
    let _one = DECODING.acquire().await.context("closed")?;
    Ok(tokio::task::spawn_blocking(move || picture(&bytes, side)).await?.ok())
}

/// The picture as a JPEG of at most `side` pixels, upright, and without what
/// cameras add (place, time, device).
fn picture(bytes: &[u8], side: u32) -> anyhow::Result<Vec<u8>> {
    let mut r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(400 << 20);
    r.limits(limits);
    let mut d = r.into_decoder()?;
    let turned = d.orientation()?;
    let mut img = DynamicImage::from_decoder(d)?;
    if img.width().max(img.height()) > side {
        img = if side < 1000 { img.thumbnail(side, side) } else { img.resize(side, side, image::imageops::FilterType::Triangle) };
    }
    img.apply_orientation(turned);
    // Transparent parts turn white, not black.
    let rgba = img.into_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (to, from) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = u32::from(from[3]);
        to.0 = [0, 1, 2].map(|i| ((u32::from(from[i]) * a + 255 * (255 - a)) / 255) as u8);
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 82).encode_image(&rgb)?;
    Ok(out)
}

/// TrueType or OpenType, what the app can load.
fn is_font(b: &[u8]) -> bool {
    b.len() > 100 && [&b"\x00\x01\x00\x00"[..], b"OTTO", b"true"].contains(&&b[..4])
}

fn known(kind: &str) -> ApiResult<()> {
    if matches!(kind, "background" | "font") {
        Ok(())
    } else {
        Err(ApiError::NotFound)
    }
}

pub async fn put(State(st): State<AppState>, user: AuthUser, Path(kind): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    known(&kind)?;
    let data = if kind == "font" {
        if !is_font(&body) || body.len() > MAX_FONT {
            return Err(ApiError::BadRequest("a TrueType or OpenType font of at most 8 MB is needed".into()));
        }
        body.to_vec()
    } else {
        let _one = DECODING.acquire().await.context("closed")?;
        tokio::task::spawn_blocking(move || picture(&body, MAX_SIDE))
            .await
            .context("picture")?
            .map_err(|_| ApiError::BadRequest("a JPEG, PNG, GIF or WebP picture is needed".into()))?
    };
    let hash = hash_raw(&data);
    let dek = st.keys.dek(&st.store, user.id).await?;
    let enc = dek.encrypt(&data, &theme_file_aad(user.id, &kind, &hash)).map_err(anyhow::Error::from)?;
    let mut tx = st.store.user_tx(user.id).await?;
    theme_files::put(&mut tx, user.id, &kind, &hash.0, &enc).await?;
    tx.commit().await?;
    Ok(Json(json!({ "hash": hash.0 })))
}

pub async fn get(State(st): State<AppState>, user: AuthUser, Path((kind, hash)): Path<(String, String)>) -> ApiResult<Response> {
    known(&kind)?;
    let mut tx = st.store.user_tx(user.id).await?;
    let enc = theme_files::get(&mut tx, &kind, &hash).await?.ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    let dek = st.keys.dek(&st.store, user.id).await?;
    let data = dek.decrypt(&enc, &theme_file_aad(user.id, &kind, &BlobHash(hash))).map_err(anyhow::Error::from)?;
    let mime = if kind == "font" { "font/sfnt" } else { "image/jpeg" };
    // The address names the content, so it never changes.
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")], data).into_response())
}

pub async fn delete(State(st): State<AppState>, user: AuthUser, Path((kind, hash)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let mut tx = st.store.user_tx(user.id).await?;
    let gone = theme_files::delete(&mut tx, &kind, &hash).await?;
    tx.commit().await?;
    if !gone {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_made_smaller_and_flat() {
        let mut big = image::RgbaImage::new(4000, 1000);
        big.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        let mut png = Vec::new();
        DynamicImage::from(big).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = picture(&png, MAX_SIDE).unwrap();
        assert_eq!(image::guess_format(&out).unwrap(), image::ImageFormat::Jpeg);
        let img = image::load_from_memory(&out).unwrap().into_rgb8();
        assert_eq!(img.dimensions(), (2560, 640));
        assert!(img.get_pixel(2000, 300).0.iter().all(|c| *c > 250));
        assert!(picture(b"<svg/>", MAX_SIDE).is_err());
        let small = image::load_from_memory(&picture(&png, 480).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (480, 120));
    }

    #[test]
    fn camera_details_are_dropped_and_the_picture_stands_upright() {
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg).encode_image(&image::RgbImage::new(40, 20)).unwrap();
        // An Exif block with orientation 6 (turned) after the start marker.
        let exif: &[u8] = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut with = jpeg[..2].to_vec();
        with.extend([0xFF, 0xE1]);
        with.extend(((exif.len() + 2) as u16).to_be_bytes());
        with.extend(exif);
        with.extend(&jpeg[2..]);
        let out = picture(&with, MAX_SIDE).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (20, 40));
        assert!(!out.windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn only_fonts_the_app_can_load() {
        let mut f = vec![0, 1, 0, 0];
        f.resize(200, 0);
        assert!(is_font(&f));
        f[..4].copy_from_slice(b"wOF2");
        assert!(!is_font(&f));
        assert!(!is_font(b"OTTO"));
    }
}
