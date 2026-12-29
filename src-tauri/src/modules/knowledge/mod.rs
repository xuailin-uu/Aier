mod chunks;
pub mod domain;
mod service;
pub mod settings;

pub use service::KnowledgeService;

pub(crate) mod document_index;
mod document_parser;
pub mod document_service;
pub mod documents;
pub mod retrieval;

mod document_trace;

#[cfg(any(feature = "desktop", test))]
mod document_download;
