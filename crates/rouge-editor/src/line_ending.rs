use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineEnding {
    #[default]
    Unix,
    Windows,
}

impl LineEnding {
    pub fn detect(text: &str) -> Self {
        let Some(at) = text.find('\n') else {
            return Self::default();
        };
        if text[..at].ends_with('\r') {
            Self::Windows
        } else {
            Self::Unix
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unix => "\n",
            Self::Windows => "\r\n",
        }
    }

    pub fn normalize(text: &str) -> Cow<'_, str> {
        if text.contains('\r') {
            Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(text)
        }
    }

    pub fn apply(self, text: &str) -> Cow<'_, str> {
        match self {
            Self::Unix => Cow::Borrowed(text),
            Self::Windows => Cow::Owned(text.replace('\n', "\r\n")),
        }
    }
}
