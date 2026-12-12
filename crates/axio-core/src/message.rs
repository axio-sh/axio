use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    User { content: Vec<Block> },
    Assistant { content: Vec<Block> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        output: String,
        #[serde(default)]
        is_error: bool,
    },
    /// An image the user attached, base64-encoded.
    Image {
        media_type: String,
        data: String,
    },
    /// A provider-specific block (Anthropic thinking) that must be sent back
    /// byte-for-byte to the provider that produced it and dropped for others.
    Opaque {
        provider: String,
        value: Value,
    },
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Message::User {
            content: vec![Block::Text { text: text.into() }],
        }
    }

    pub fn tool_calls(&self) -> Vec<(&str, &str, &Value)> {
        match self {
            Message::Assistant { content } => content
                .iter()
                .filter_map(|b| match b {
                    Block::ToolCall { id, name, input } => {
                        Some((id.as_str(), name.as_str(), input))
                    }
                    _ => None,
                })
                .collect(),
            Message::User { .. } => Vec::new(),
        }
    }

    /// The message's text. What is said before and after a call the
    /// provider ran inside the reply (a web search) is two paragraphs; the
    /// pieces a cited answer arrives in are one.
    pub fn text(&self) -> String {
        self.said().to_string()
    }

    /// [`Message::text`] without building it, for writing straight into a
    /// request.
    pub(crate) fn said(&self) -> Said<'_> {
        Said(match self {
            Message::User { content } | Message::Assistant { content } => content,
        })
    }
}

/// A message's text as `Display`; see [`Message::text`].
pub(crate) struct Said<'a>(&'a [Block]);

impl Said<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        !self
            .0
            .iter()
            .any(|b| matches!(b, Block::Text { text } if !text.is_empty()))
    }
}

impl std::fmt::Display for Said<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut written = false;
        let mut called = false;
        for b in self.0 {
            match b {
                Block::Text { text } if !text.is_empty() => {
                    if called && written {
                        f.write_str("\n\n")?;
                    }
                    called = false;
                    written = true;
                    f.write_str(text)?;
                }
                Block::Opaque { value, .. } if value["type"] == "server_tool_use" => called = true,
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(text: &str) -> Block {
        Block::Text { text: text.into() }
    }

    fn opaque(value: Value) -> Block {
        Block::Opaque {
            provider: "anthropic".into(),
            value,
        }
    }

    #[test]
    fn text_around_a_search_is_two_paragraphs_and_a_cited_answer_is_one() {
        let reply = Message::Assistant {
            content: vec![
                text("I'll look that up."),
                opaque(json!({"type": "server_tool_use", "name": "web_search"})),
                opaque(json!({"type": "web_search_tool_result"})),
                text("It was "),
                text("1916"),
                opaque(json!({"type": "axio_citations", "citations": []})),
                text(", in Petoskey."),
            ],
        };
        assert_eq!(
            reply.text(),
            "I'll look that up.\n\nIt was 1916, in Petoskey."
        );
        // A search before any text, or after the last of it, adds nothing.
        let bare = Message::Assistant {
            content: vec![
                opaque(json!({"type": "server_tool_use"})),
                text("Found."),
                opaque(json!({"type": "server_tool_use"})),
            ],
        };
        assert_eq!(bare.text(), "Found.");
    }
}
