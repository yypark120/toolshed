/// An error worded for the person using the tool: the message is shown as is.
///
/// Any `Display` error converts into it, so `?` works on io, image, PDF and JSON errors alike, and
/// `"message".into()` or [`bail!`](crate::bail) makes one from text. (It doesn't implement
/// `Display` itself: that is what lets the blanket conversion exist.)
#[derive(Debug, Clone)]
pub struct ToolError {
    pub message: String,
    pub cancelled: bool,
}

pub type Result<T> = std::result::Result<T, ToolError>;

impl ToolError {
    pub fn msg(message: impl Into<String>) -> Self {
        ToolError { message: message.into(), cancelled: false }
    }

    /// The user pressed Cancel. Shown as "Cancelled" and never reported as a failure.
    pub fn cancelled() -> Self {
        ToolError { message: "Cancelled".into(), cancelled: true }
    }
}

impl<E: std::fmt::Display> From<E> for ToolError {
    fn from(e: E) -> Self {
        ToolError::msg(e.to_string())
    }
}

/// `bail!("Couldn't read {name}")`: return a [`ToolError`] with that message.
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err($crate::ToolError::msg(format!($($arg)*)))
    };
}

/// `err!("…")`: a [`ToolError`] value, for `ok_or_else` and `map_err`.
#[macro_export]
macro_rules! err {
    ($($arg:tt)*) => {
        $crate::ToolError::msg(format!($($arg)*))
    };
}
