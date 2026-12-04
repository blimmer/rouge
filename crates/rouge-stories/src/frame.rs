use rouge::core::Size;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Frame {
    #[default]
    Fit,
    Phone,
    Tablet,
    Desktop,
    Sized(f32, f32),
}

impl Frame {
    pub const PRESETS: [Frame; 4] = [Frame::Fit, Frame::Phone, Frame::Tablet, Frame::Desktop];

    pub fn size(self) -> Option<Size> {
        let (width, height) = match self {
            Frame::Fit => return None,
            Frame::Phone => (390.0, 844.0),
            Frame::Tablet => (820.0, 1180.0),
            Frame::Desktop => (1280.0, 800.0),
            Frame::Sized(width, height) => (width, height),
        };
        Some(Size::new(width, height))
    }
}
