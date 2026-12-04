//! Renderer-neutral Markdown documents and append streams.
mod document;
#[cfg(feature = "editor")]
mod rich;
mod stream;
mod text;

pub use document::*;
#[cfg(feature = "editor")]
pub use rich::{MarkdownRules, MentionSyntax, RichText};
pub use stream::{
    MarkdownParseStats, MarkdownStream, MarkdownStreamChanges, MarkdownStreamIdentity,
    MarkdownStreamUpdate,
};
pub use text::{MarkdownLinkRange, MarkdownMarkRange, MarkdownMarks, MarkdownText};
