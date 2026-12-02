//! Pure resource arithmetic and bounded image-header probing.

use thiserror::Error;

pub const MAX_IMAGE_HEADER_PROBE_BYTES: usize = 64 * 1024;

pub fn checked_base64_encoded_len(input_bytes: usize) -> Result<usize, ImageResourceError> {
    input_bytes
        .checked_add(2)
        .and_then(|value| value.checked_div(3))
        .and_then(|value| value.checked_mul(4))
        .ok_or(ImageResourceError::SizeOverflow)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

pub fn probe_image_dimensions(bytes: &[u8]) -> Result<Option<ImageDimensions>, ImageResourceError> {
    let bytes = &bytes[..bytes.len().min(MAX_IMAGE_HEADER_PROBE_BYTES)];
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return Err(ImageResourceError::MalformedKnownHeader);
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().expect("fixed PNG width"));
        let height = u32::from_be_bytes(bytes[20..24].try_into().expect("fixed PNG height"));
        return dimensions(width, height).map(Some);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let mut cursor = 2;
        while cursor + 4 <= bytes.len() {
            if bytes[cursor] != 0xff {
                return Err(ImageResourceError::MalformedKnownHeader);
            }
            while cursor < bytes.len() && bytes[cursor] == 0xff {
                cursor += 1;
            }
            let Some(&marker) = bytes.get(cursor) else {
                break;
            };
            cursor += 1;
            if matches!(marker, 0xd8 | 0xd9) {
                continue;
            }
            let length = bytes
                .get(cursor..cursor + 2)
                .map(|value| {
                    u16::from_be_bytes(value.try_into().expect("fixed JPEG length")) as usize
                })
                .ok_or(ImageResourceError::MalformedKnownHeader)?;
            if length < 2 || cursor + length > bytes.len() {
                return Ok(None);
            }
            if matches!(
                marker,
                0xc0 | 0xc1
                    | 0xc2
                    | 0xc3
                    | 0xc5
                    | 0xc6
                    | 0xc7
                    | 0xc9
                    | 0xca
                    | 0xcb
                    | 0xcd
                    | 0xce
                    | 0xcf
            ) {
                if length < 7 {
                    return Err(ImageResourceError::MalformedKnownHeader);
                }
                let height = u16::from_be_bytes(
                    bytes[cursor + 3..cursor + 5]
                        .try_into()
                        .expect("fixed JPEG height"),
                ) as u32;
                let width = u16::from_be_bytes(
                    bytes[cursor + 5..cursor + 7]
                        .try_into()
                        .expect("fixed JPEG width"),
                ) as u32;
                return dimensions(width, height).map(Some);
            }
            cursor += length;
        }
        return Ok(None);
    }
    Ok(None)
}

fn dimensions(width: u32, height: u32) -> Result<ImageDimensions, ImageResourceError> {
    if width == 0 || height == 0 {
        Err(ImageResourceError::MalformedKnownHeader)
    } else {
        Ok(ImageDimensions { width, height })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ImageResourceError {
    #[error("image resource size arithmetic overflow")]
    SizeOverflow,
    #[error("recognized image header is malformed")]
    MalformedKnownHeader,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_length_is_checked_and_exact_at_boundaries() {
        assert_eq!(checked_base64_encoded_len(0), Ok(0));
        assert_eq!(checked_base64_encoded_len(1), Ok(4));
        assert_eq!(checked_base64_encoded_len(2), Ok(4));
        assert_eq!(checked_base64_encoded_len(3), Ok(4));
        assert_eq!(checked_base64_encoded_len(4), Ok(8));
        assert_eq!(
            checked_base64_encoded_len(usize::MAX),
            Err(ImageResourceError::SizeOverflow)
        );
    }

    #[test]
    fn bounded_probe_reads_png_and_jpeg_headers_without_decoding_pixels() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1024_u32.to_be_bytes());
        png.extend_from_slice(&768_u32.to_be_bytes());
        assert_eq!(
            probe_image_dimensions(&png).unwrap(),
            Some(ImageDimensions {
                width: 1024,
                height: 768
            })
        );

        let jpeg = [
            0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x03, 0x00, 0x04, 0x00, 0x01, 0x01, 0x11,
            0x00, 0xff, 0xd9,
        ];
        assert_eq!(
            probe_image_dimensions(&jpeg).unwrap(),
            Some(ImageDimensions {
                width: 1024,
                height: 768
            })
        );
        assert_eq!(probe_image_dimensions(b"not-an-image").unwrap(), None);
    }

    #[test]
    fn truncated_known_header_is_unknown_or_malformed_without_unbounded_reads() {
        assert_eq!(
            probe_image_dimensions(b"\x89PNG\r\n\x1a\n"),
            Err(ImageResourceError::MalformedKnownHeader)
        );
        assert_eq!(probe_image_dimensions(&[0xff, 0xd8, 0xff, 0xc0]), Ok(None));
        let oversized_unknown = vec![0_u8; MAX_IMAGE_HEADER_PROBE_BYTES * 2];
        assert_eq!(probe_image_dimensions(&oversized_unknown).unwrap(), None);
    }
}
