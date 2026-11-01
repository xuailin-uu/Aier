use super::protocol::CollectionProtocol;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionRequestSettings {
    pub protocol: CollectionProtocol,
    #[serde(default)]
    pub follow_debug: bool,
    pub save_history: bool,
    pub use_cookies: bool,
    pub request_id: bool,
    pub verify_ssl: bool,
    pub omit_empty_equals: bool,
    pub url_suggestions: bool,
}
impl Default for CollectionRequestSettings {
    fn default() -> Self {
        Self {
            protocol: CollectionProtocol::Auto,
            follow_debug: false,
            save_history: true,
            use_cookies: true,
            request_id: true,
            verify_ssl: true,
            omit_empty_equals: true,
            url_suggestions: true,
        }
    }
}
