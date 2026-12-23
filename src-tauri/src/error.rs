use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppErrorDto {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub request_id: String,
    pub field: Option<String>,
}

impl AppErrorDto {
    #[track_caller]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let code = code.into();
        let request_id = uuid::Uuid::new_v4().to_string();
        crate::infrastructure::developer_diagnostics::application_error(
            &code,
            &request_id,
            std::panic::Location::caller(),
        );
        Self {
            code,
            message: message.into(),
            retryable: false,
            request_id,
            field: None,
        }
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }
}

impl std::fmt::Display for AppErrorDto {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} ({})", self.message, self.request_id)
    }
}

impl std::error::Error for AppErrorDto {}

pub type AppResult<T> = Result<T, AppErrorDto>;

pub trait ResultExt<T> {
    fn app_error(self, code: &'static str, message: &'static str) -> AppResult<T>;
}

impl<T, E> ResultExt<T> for Result<T, E>
where
    E: std::fmt::Display,
{
    fn app_error(self, code: &'static str, message: &'static str) -> AppResult<T> {
        self.map_err(|error| {
            tracing::error!(error = %error, error_code = code, "application operation failed");
            AppErrorDto::new(code, message)
        })
    }
}
