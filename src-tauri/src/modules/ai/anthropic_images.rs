use super::{
    AiApiFormat, AiChatRequestMessage, AiChatRequestPart, AppErrorDto, AppResult,
    parse_base64_data_url,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageReader, codecs::jpeg::JpegEncoder};
use std::{borrow::Cow, io::Cursor};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

// The Messages gateway checks source.data (Base64 bytes), not the source file size.
const MAX_ENCODED: usize = 10 * 1024 * 1024;
static IMAGE_WORKER: Semaphore = Semaphore::const_new(1);

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.invalid_attachment",
        "图片编码超过 10 MiB，无法生成适用于 Anthropic Messages 的副本，请缩小图片后重试",
    )
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("ai.cancelled", "图片处理已取消")
}

fn fit(data: &str, cancellation: &CancellationToken) -> AppResult<String> {
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    let bytes = STANDARD.decode(data).map_err(|_| invalid())?;
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| invalid())?
        .into_decoder()
        .map_err(|_| invalid())?;
    if decoder.total_bytes() > super::super::attachments::PAYLOAD_BYTES as u64 {
        return Err(invalid());
    }
    let orientation = decoder.orientation().map_err(|_| invalid())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| invalid())?;
    image.apply_orientation(orientation);
    // Preserve transparency for screenshots. JPEG photos are re-encoded at full resolution first.
    loop {
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let mut output = Vec::new();
        let mime = if image.color().has_alpha() {
            image
                .write_to(&mut Cursor::new(&mut output), image::ImageFormat::Png)
                .map_err(|_| invalid())?;
            "image/png"
        } else {
            JpegEncoder::new_with_quality(&mut output, 90)
                .encode_image(&image.to_rgb8())
                .map_err(|_| invalid())?;
            "image/jpeg"
        };
        if output.len().div_ceil(3) * 4 <= MAX_ENCODED {
            return Ok(format!("data:{mime};base64,{}", STANDARD.encode(output)));
        }
        if image.width() <= 1 && image.height() <= 1 {
            return Err(invalid());
        }
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        image = image.thumbnail(
            (image.width() * 3 / 4).max(1),
            (image.height() * 3 / 4).max(1),
        );
    }
}

pub(super) async fn prepare<'a>(
    format: AiApiFormat,
    messages: &'a [AiChatRequestMessage],
    cancellation: &CancellationToken,
) -> AppResult<Cow<'a, [AiChatRequestMessage]>> {
    let mut prepared = Cow::Borrowed(messages);
    if format != AiApiFormat::AnthropicMessages {
        return Ok(prepared);
    }
    for (i, message) in messages.iter().enumerate() {
        for (j, part) in message.parts.iter().enumerate() {
            let AiChatRequestPart::ImageDataUrl(url) = part else {
                continue;
            };
            let (_, data) = parse_base64_data_url(url)?;
            if data.len() <= MAX_ENCODED {
                continue;
            }
            let permit = tokio::select! {
                _ = cancellation.cancelled() => return Err(cancelled()),
                result = IMAGE_WORKER.acquire() => result.map_err(|_| cancelled())?,
            };
            let data = data.to_owned();
            let token = cancellation.clone();
            let replacement = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                fit(&data, &token)
            })
            .await
            .map_err(|_| invalid())??;
            if cancellation.is_cancelled() {
                return Err(cancelled());
            }
            tracing::info!(target: "ai_agent::diagnostics",
                message_index = i, part_index = j, original_bytes = url.len(),
                request_bytes = replacement.len(), "Prepared oversized Messages image for transport"
            );
            prepared.to_mut()[i].parts[j] = AiChatRequestPart::ImageDataUrl(replacement);
        }
    }
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fits_history_on_both_wire_paths_without_changing_original() {
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .encode_image(&image::RgbImage::new(20, 15))
            .unwrap();
        jpeg.resize(8_185_287, 0);
        let data = STANDARD.encode(jpeg);
        assert_eq!(data.len(), 10_913_716);
        let history = [
            AiChatRequestMessage {
                role: "user",
                parts: vec![AiChatRequestPart::ImageDataUrl(format!(
                    "data:image/jpeg;base64,{data}"
                ))],
            },
            AiChatRequestMessage {
                role: "user",
                parts: vec![AiChatRequestPart::Text("next".into())],
            },
        ];
        let token = CancellationToken::new();
        let format = AiApiFormat::AnthropicMessages;
        let prepared = prepare(format, &history, &token).await.unwrap();
        let direct = super::super::render_chat_request_message(format, &prepared[0]).unwrap();
        let agent =
            super::super::render_agent_message(format, &prepared[0], &mut Default::default())
                .unwrap();
        let encoded = direct["content"][0]["source"]["data"].as_str().unwrap();
        assert!(encoded.len() <= MAX_ENCODED);
        assert_eq!(
            agent["content"][0]["image_url"]["url"],
            format!("data:image/jpeg;base64,{encoded}")
        );
        assert_eq!(
            image::load_from_memory(&STANDARD.decode(encoded).unwrap())
                .unwrap()
                .width(),
            20
        );
        assert!(
            matches!(&history[0].parts[0], AiChatRequestPart::ImageDataUrl(url) if url.ends_with(&data))
        );
        assert!(matches!(
            prepare(AiApiFormat::Responses, &history, &token)
                .await
                .unwrap(),
            Cow::Borrowed(_)
        ));
    }

    #[tokio::test]
    async fn accepts_exact_boundary_and_rejects_invalid_oversize() {
        let mut history = [AiChatRequestMessage {
            role: "user",
            parts: vec![AiChatRequestPart::ImageDataUrl(format!(
                "data:image/png;base64,{}",
                "A".repeat(MAX_ENCODED)
            ))],
        }];
        let token = CancellationToken::new();
        let format = AiApiFormat::AnthropicMessages;
        assert!(matches!(
            prepare(format, &history, &token).await.unwrap(),
            Cow::Borrowed(_)
        ));
        if let AiChatRequestPart::ImageDataUrl(url) = &mut history[0].parts[0] {
            url.push_str("AAAA");
        }
        assert!(prepare(format, &history, &token).await.is_err());
    }
}
