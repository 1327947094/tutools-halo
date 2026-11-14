//! 文本层：按原版顺序做字节解码，不引入第三方编码库。

pub mod encoding;

pub use encoding::{decode_gb18030, decode_text, decode_utf8_or_gb18030};
