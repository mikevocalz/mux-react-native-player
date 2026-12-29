use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: Option<u64>,
    pub thumbnail: Option<String>,
    pub description: Option<String>,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    #[default]
    Auto,
    #[serde(rename = "360")]
    P360,
    #[serde(rename = "480")]
    P480,
    #[serde(rename = "720")]
    P720,
    #[serde(rename = "1080")]
    P1080,
}

impl Quality {
    // A single compatible progressive stream, never separate audio/video URLs.
    pub fn progressive_selector(self, audio_only: bool) -> &'static str {
        if audio_only {
            return "bestaudio[ext=m4a]";
        }
        match self {
            Self::Auto => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a]",
            Self::P360 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=360]",
            Self::P480 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=480]",
            Self::P720 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=720]",
            Self::P1080 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=1080]",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_ids() {
        for bad in ["https://example.com", "../abcdefgh", "abcdefghij!", "abcdefghijé", "--help"] {
            assert!(!valid_id(bad));
        }
        assert!(valid_id("a_B-cD12345"));
    }
    #[test]
    fn selectors_are_fixed_and_progressive() {
        assert!(Quality::P720.progressive_selector(false).contains("height<=720"));
        assert!(!Quality::Auto.progressive_selector(false).contains('+'));
        assert_eq!(Quality::Auto.progressive_selector(true), "bestaudio[ext=m4a]");
    }
}
