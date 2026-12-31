use thiserror::Error;

#[derive(Debug, Error)]
pub enum PdfDecompError {
    #[error("PDF error: {0}")]
    Pdf(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("content stream error: {0}")]
    Content(String),
    #[error("font error: {0}")]
    Font(String),
    #[error("reflow error: {0}")]
    Reflow(String),
    #[error("patch error: {0}")]
    Patch(String),
    #[error("block {0} not found")]
    BlockNotFound(u64),
    #[error("block {0} is not editable: {1}")]
    NotEditable(u64, String),
    #[error("page {0} not found")]
    PageNotFound(u32),
    #[error("document is encrypted; only standard empty-user-password encrypted PDFs are supported")]
    Encrypted,
    #[error("scanner error: {0}")]
    Scanner(String),
    #[error("render error: {0}")]
    Render(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

impl From<lopdf::Error> for PdfDecompError {
    fn from(value: lopdf::Error) -> Self {
        Self::Pdf(value.to_string())
    }
}

pub type Result<T> = std::result::Result<T, PdfDecompError>;
