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

fn id_bytes(id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 11 && id_bytes(id)
}

/// Most entries a playlist listing returns; later entries are not admitted.
pub const PLAYLIST_ENTRY_LIMIT: usize = 200;

/// Public playlist kinds only: user playlists (PL), channel uploads (UU),
/// album playlists (OL) and mixes (RD). Account-bound lists such as liked
/// videos (LL) or watch later (WL) are refused.
pub fn valid_playlist_id(id: &str) -> bool {
    (13..=64).contains(&id.len())
        && ["PL", "UU", "OL", "RD"].iter().any(|prefix| id.starts_with(prefix))
        && id_bytes(id)
}

/// The playlist ID in a bare ID or an https youtube.com link with `list=`,
/// such as a share link; its other parameters (`si=`, `index=`) are ignored.
pub fn playlist_id_from(input: &str) -> Option<String> {
    let raw = input.trim();
    if valid_playlist_id(raw) {
        return Some(raw.to_string());
    }
    let rest = raw.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com"].contains(&host) {
        return None;
    }
    let query = path.split_once('?')?.1.split('#').next()?;
    let list = query.split('&').find_map(|pair| pair.strip_prefix("list="))?;
    valid_playlist_id(list).then(|| list.to_string())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub entries: Vec<Video>,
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
    /// The query value this quality deserializes from.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::P360 => "360",
            Self::P480 => "480",
            Self::P720 => "720",
            Self::P1080 => "1080",
        }
    }

    // A single compatible progressive stream served over plain HTTPS.
    pub fn progressive_selector(self, audio_only: bool) -> &'static str {
        if audio_only {
            return "bestaudio[ext=m4a][protocol=https]";
        }
        match self {
            Self::Auto => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][protocol=https]",
            Self::P360 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][protocol=https][height<=360]",
            Self::P480 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][protocol=https][height<=480]",
            Self::P720 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][protocol=https][height<=720]",
            Self::P1080 => "best[ext=mp4][vcodec^=avc1][acodec^=mp4a][protocol=https][height<=1080]",
        }
    }

    /// An AVC video file plus an AAC audio file, for a DASH manifest. `Auto` is 1080p.
    pub fn adaptive_selector(self) -> &'static str {
        match self {
            Self::P360 => "bestvideo[ext=mp4][vcodec^=avc1][protocol=https][height<=360]+bestaudio[ext=m4a][protocol=https]",
            Self::P480 => "bestvideo[ext=mp4][vcodec^=avc1][protocol=https][height<=480]+bestaudio[ext=m4a][protocol=https]",
            Self::P720 => "bestvideo[ext=mp4][vcodec^=avc1][protocol=https][height<=720]+bestaudio[ext=m4a][protocol=https]",
            Self::Auto | Self::P1080 =>
                "bestvideo[ext=mp4][vcodec^=avc1][protocol=https][height<=1080]+bestaudio[ext=m4a][protocol=https]",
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
    fn reads_playlist_ids_from_links() {
        let id = "PLlpcXC1Zp24ZElBgg2yAtSHADJlLJRk8G";
        assert_eq!(playlist_id_from(id).as_deref(), Some(id));
        assert_eq!(
            playlist_id_from(&format!("https://youtube.com/playlist?list={id}&si=JUPKjBG_fsGieQGV")).as_deref(),
            Some(id)
        );
        assert_eq!(
            playlist_id_from(&format!("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list={id}#t=3")).as_deref(),
            Some(id)
        );
        assert_eq!(playlist_id_from(&format!("http://youtube.com/playlist?list={id}")), None);
        assert_eq!(playlist_id_from(&format!("https://youtube.com.evil.example/playlist?list={id}")), None);
        assert_eq!(playlist_id_from("https://youtube.com/playlist?list=LLabcdefghijklmnop"), None);
        assert_eq!(playlist_id_from("https://youtube.com/playlist"), None);
    }

    #[test]
    fn accepts_public_playlist_ids_only() {
        for good in ["PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf", "UUBR8-60-B28hp2BmDPdntcQ",
            "OLAK5uy_kXn0dN6x4bVf6Z8cJ0d9xQb1vW2Yt3Rk5", "RDdQw4w9WgXcQ"] {
            assert!(valid_playlist_id(good), "{good}");
        }
        for bad in ["LLabcdefghijklmnop", "WLabcdefghijklmnop", "PLshort", "PLabc/def/ghijkl",
            "PLabcdefghijk lmn", "PLabcdefghijké", "--flat-playlist", "https://youtube.com/playlist?list=PLabcdefghijk",
            &format!("PL{}", "a".repeat(63))] {
            assert!(!valid_playlist_id(bad), "{bad}");
        }
        assert!(valid_playlist_id(&format!("PL{}", "a".repeat(62))));
    }
    #[test]
    fn selectors_are_fixed_and_progressive() {
        assert!(Quality::P720.progressive_selector(false).contains("height<=720"));
        assert!(!Quality::Auto.progressive_selector(false).contains('+'));
        assert_eq!(Quality::Auto.progressive_selector(true), "bestaudio[ext=m4a][protocol=https]");
        for quality in [Quality::Auto, Quality::P360, Quality::P480, Quality::P720, Quality::P1080] {
            assert!(quality.progressive_selector(false).contains("[protocol=https]"));
            let pair = quality.adaptive_selector();
            assert_eq!(pair.matches("[protocol=https]").count(), 2, "{pair}");
            assert_eq!(pair.matches('+').count(), 1, "{pair}");
        }
        assert!(Quality::Auto.adaptive_selector().contains("height<=1080"));
        assert!(Quality::P480.adaptive_selector().contains("height<=480"));
        assert_eq!(Quality::P1080.as_str(), "1080");
        assert_eq!(Quality::Auto.as_str(), "auto");
    }
}
