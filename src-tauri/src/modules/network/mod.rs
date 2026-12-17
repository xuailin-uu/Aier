pub mod domain;
mod egress;
mod service;

pub use service::NetworkService;
pub(crate) use service::is_public_ip;
