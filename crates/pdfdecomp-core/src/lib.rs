pub mod anchor;
pub mod error;
pub mod font;
pub mod ir;
pub mod layout_onnx;
pub mod parser;
pub mod patcher;
pub mod pipeline;
pub mod reflow;
pub mod render;
pub mod scanner;

pub use error::{PdfDecompError, Result};
pub use ir::*;
pub use pipeline::{open_document, open_document_from_path, DocumentSession};
