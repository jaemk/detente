//! Pictures read from the web: which of those a comment on GitHub shows are read (REVIEW-1), and
//! what a picture is encoded as.

use crate::github::GITHUB;

/// The largest picture of a comment read, in bytes: what GitHub lets attach.
const LIMIT: u64 = 10 << 20;

/// What is between the two URLs of a [`themed`] picture: a fragment, which is not asked for.
const DARK: &str = "#detente-dark=";

/// The URL of a picture that has a version for light themes and one for dark ones.
pub(crate) fn themed(light: &str, dark: &str) -> String {
    format!("{light}{DARK}{dark}")
}

/// The URL of a picture for light themes and for dark ones: twice `url`, unless it is [`themed`].
pub fn versions(url: &str) -> (&str, &str) {
    url.split_once(DARK).unwrap_or((url, url))
}

/// What a picture is encoded as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
}

/// A picture, encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub format: Format,
    pub bytes: Vec<u8>,
}

impl Picture {
    /// The picture in `bytes`, by how they start; `None` when they are not one, and for an SVG.
    pub fn new(bytes: Vec<u8>) -> Option<Picture> {
        let format = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => Format::Png,
            [0xff, 0xd8, 0xff, ..] => Format::Jpeg,
            [b'G', b'I', b'F', b'8', ..] => Format::Gif,
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Format::Webp,
            _ => return None,
        };
        Some(Picture { format, bytes })
    }
}

/// Where on GitHub a picture is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum From {
    /// Attached to a comment.
    Attached,
    /// A file of a repository, or an account's picture.
    File,
    /// Drawn by GitHub, as an SVG.
    Badge,
}

/// Where on GitHub `url` is from. `None` for one that is not read: anyone can put any URL in a
/// comment, and asking for it says who reads the comment, or reaches what only this machine can.
fn from(url: &str) -> Option<From> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let path = path.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.split('/').collect();
    let host = host.to_ascii_lowercase();
    if host == GITHUB {
        return match parts[..] {
            ["user-attachments", "assets", _] => Some(From::Attached),
            [_, _, "assets", _, _] => Some(From::Attached),
            [_, _, "raw", _, _, ..] => Some(From::File),
            [_, _, "actions", "workflows", _, "badge.svg"] => Some(From::Badge),
            [_, _, "workflows", _, "badge.svg"] => Some(From::Badge),
            _ => None,
        };
    }
    match host.as_str() {
        // The latter has those of Copilot's reviews.
        "dependabot-badges.githubapp.com" | "github.githubassets.com" => Some(From::Badge),
        // Names without a port or a user, which are no part of these.
        _ if host
            .strip_suffix(".githubusercontent.com")
            .is_some_and(|name| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }) =>
        {
            Some(From::File)
        }
        _ => None,
    }
}

/// Whether [`Pictures::read`] reads the picture at `url`.
pub fn is_read(url: &str) -> bool {
    from(url).is_some()
}

/// Reads the pictures comments on github.com show.
pub struct Pictures {
    agent: ureq::Agent,
    token: fn(&str) -> Result<String, String>,
}

impl Default for Pictures {
    fn default() -> Self {
        Pictures {
            agent: crate::github::agent(),
            token: crate::github::token_for,
        }
    }
}

impl Pictures {
    /// The picture at `url`, when it is one [`is_read`] says is read. One attached in a private
    /// repository is asked for again with the token, which only github.com is sent: it is not
    /// passed on to where that leads.
    pub fn read(&self, url: &str) -> Result<Picture, String> {
        let from = from(url).ok_or("not a picture on GitHub")?;
        let mut answer = self.ask(url, None)?;
        if answer.status() == 404 && from == From::Attached {
            answer = self.ask(url, Some(&(self.token)(GITHUB)?))?;
        }
        if !answer.status().is_success() {
            return Err(format!("GitHub answered {}", answer.status()));
        }
        let bytes = (answer.body_mut().with_config().limit(LIMIT).read_to_vec())
            .map_err(|e| format!("the picture was not read: {e}"))?;
        decode(from, bytes)
    }

    fn ask(
        &self,
        url: &str,
        token: Option<&str>,
    ) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut request = (self.agent.get(url))
            .config()
            .https_only(true)
            .build()
            .header("User-Agent", concat!("detente/", env!("CARGO_PKG_VERSION")));
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        (request.call()).map_err(|e| format!("could not reach GitHub: {e}"))
    }
}

/// The picture in `bytes`. Only GitHub's own badges are taken as SVG: one can say it is of any
/// size, which drawing it takes the memory of.
fn decode(from: From, bytes: Vec<u8>) -> Result<Picture, String> {
    if from == From::Badge && bytes.trim_ascii_start().starts_with(b"<") {
        return Ok(Picture {
            format: Format::Svg,
            bytes,
        });
    }
    Picture::new(bytes).ok_or_else(|| "not a PNG, JPEG, GIF, or WebP".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_how_it_starts() {
        let format = |bytes: &[u8]| Picture::new(bytes.to_vec()).map(|p| p.format);
        assert_eq!(format(&[0x89, b'P', b'N', b'G', 1]), Some(Format::Png));
        assert_eq!(format(&[0xff, 0xd8, 0xff, 0xe0]), Some(Format::Jpeg));
        assert_eq!(format(b"GIF89a"), Some(Format::Gif));
        assert_eq!(format(b"RIFF1234WEBPVP8 "), Some(Format::Webp));
        assert_eq!(format(b"<svg/>"), None);
        assert_eq!(format(b""), None);
    }

    #[test]
    fn only_pictures_on_github_are_read() {
        for (url, is) in [
            (
                "https://github.com/user-attachments/assets/e9-1",
                From::Attached,
            ),
            ("https://GitHub.com/o/n/assets/12/e9-1", From::Attached),
            (
                "https://github.com/o/n/raw/main/docs/a.png?raw=1",
                From::File,
            ),
            (
                "https://user-images.githubusercontent.com/1/a.png",
                From::File,
            ),
            (
                "https://github.com/o/n/actions/workflows/ci.yml/badge.svg?branch=main",
                From::Badge,
            ),
            (
                "https://dependabot-badges.githubapp.com/badges/score?a=b",
                From::Badge,
            ),
            (
                "https://github.githubassets.com/static/images/icons/a-dark.svg",
                From::Badge,
            ),
        ] {
            assert_eq!(from(url), Some(is), "{url}");
        }
        for url in [
            "http://github.com/user-attachments/assets/e9",
            "https://github.com/login/oauth/authorize",
            "https://github.com/o/n/blob/main/a.png",
            "https://github.com@evil.example/user-attachments/assets/e9",
            "https://github.com:8443/user-attachments/assets/e9",
            "https://github.com.evil.example/user-attachments/assets/e9",
            "https://evil.example/a.githubusercontent.com/a.png",
            "https://evil.example?.githubusercontent.com/a.png",
            "https://.githubusercontent.com/a.png",
            "https://img.shields.io/badge/a-b",
            "https://localhost/a.png",
            "https://192.168.1.1/reboot",
            "file:///etc/passwd",
            "docs/a.png",
            "",
        ] {
            assert!(!is_read(url), "{url}");
        }
        assert!(Pictures::default().read("https://localhost/a.png").is_err());
    }

    #[test]
    fn a_picture_has_a_version_for_each_theme() {
        let (light, dark) = ("https://x.y/l.svg", "https://x.y/d.svg");
        assert_eq!(versions(&themed(light, dark)), (light, dark));
        assert_eq!(versions(light), (light, light));
    }

    #[test]
    fn only_github_s_badges_are_svg() {
        let svg = || b"\n<svg/>".to_vec();
        assert_eq!(decode(From::Badge, svg()).unwrap().format, Format::Svg);
        assert!(decode(From::Attached, svg()).is_err());
        assert!(decode(From::File, svg()).is_err());
        assert_eq!(
            decode(From::Badge, b"GIF89a".to_vec()).unwrap().format,
            Format::Gif
        );
    }
}
