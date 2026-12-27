//! In-process projection only. Keep the display position of reasoning, never the
//! request, tool arguments, credentials, or a second transcript of the response.
use serde::{Deserialize, Serialize};
use specta::Type;

use super::chat::{AiChatUsage, AiChatWebSearch};
use super::transient_chat::MAX_ASSISTANT_MESSAGE_BYTES;

#[derive(Debug, Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiReasoningPart {
    raw: String,
    tool_count: u32,
    text_offset_utf16: u32,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiReasoningSnapshot {
    parts: Vec<AiReasoningPart>,
    boundary: bool,
    pub incomplete: bool,
}

#[derive(Default)]
pub(super) struct StreamDisplay {
    pub usage: Option<AiChatUsage>,
    pub search: Option<AiChatWebSearch>,
    pub ssh_active: bool,
    pub thought: AiReasoningSnapshot,
    tool_count: u32,
    text_offset_utf16: u32,
    retained_bytes: usize,
}

impl StreamDisplay {
    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }

    pub fn tools(&mut self, count: usize) {
        self.tool_count = u32::try_from(count).unwrap_or(u32::MAX);
        self.thought.boundary = true;
    }

    pub fn text(&mut self, delta: &str, snapshot: bool) {
        let start = if snapshot { 0 } else { self.text_offset_utf16 };
        let length = u32::try_from(delta.encode_utf16().count()).unwrap_or(u32::MAX);
        self.text_offset_utf16 = start.saturating_add(length);
        self.thought.boundary = true;
    }

    pub fn reason(&mut self, delta: &str) {
        if delta.is_empty() || self.thought.incomplete {
            return;
        }
        let new_part = self.thought.boundary || self.thought.parts.is_empty();
        let bytes = self
            .retained_bytes
            .saturating_add(delta.len())
            .saturating_add(if new_part {
                size_of::<AiReasoningPart>()
            } else {
                0
            });
        // Replay has one existing response budget per active task, independent
        // of model output and live delivery. Never present a prefix as complete.
        if bytes > MAX_ASSISTANT_MESSAGE_BYTES {
            self.thought.incomplete = true;
            return;
        }
        self.retained_bytes = bytes;
        if new_part {
            self.thought.parts.push(AiReasoningPart {
                raw: delta.to_owned(),
                tool_count: self.tool_count,
                text_offset_utf16: self.text_offset_utf16,
            });
        } else if let Some(last) = self.thought.parts.last_mut() {
            last.raw.push_str(delta);
        }
        self.thought.boundary = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_coalesces_fragments_and_preserves_webview_positions() {
        let mut stream = StreamDisplay::default();
        stream.reason("first");
        stream.reason(" continuation");
        stream.text("a🚀", false);
        stream.tools(3);
        stream.reason("second");
        assert_eq!(stream.thought.parts.len(), 2);
        assert_eq!(stream.thought.parts[0].raw, "first continuation");
        assert_eq!(stream.thought.parts[1].text_offset_utf16, 3);
        assert_eq!(stream.thought.parts[1].tool_count, 3);
        stream.text("重", true);
        stream.reason("third");
        assert_eq!(stream.thought.parts[2].text_offset_utf16, 1);
        stream.reason(&"x".repeat(MAX_ASSISTANT_MESSAGE_BYTES));
        assert!(stream.thought.incomplete);
        assert_eq!(stream.thought.parts[2].raw, "third");
    }
}
