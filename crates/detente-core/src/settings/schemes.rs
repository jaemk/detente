//! Built-in syntax color schemes (WORKSP-11), named by `syntax_scheme` in `[colors.light]` or
//! `[colors.dark]`. A scheme gives a color to each token kind of
//! [`SYNTAX_KINDS`](super::SYNTAX_KINDS) but `emphasis` and `emphasis.strong`, which are styles.

use std::collections::BTreeMap;

/// A syntax color scheme: a color for each role a token kind takes ([`ROLES`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    pub name: &'static str,
    /// Whether it is made for a dark background.
    pub dark: bool,
    /// Plain text and variables.
    pub text: &'static str,
    pub comment: &'static str,
    pub keyword: &'static str,
    pub function: &'static str,
    /// Types, constructors, and enums.
    pub kind: &'static str,
    pub string: &'static str,
    pub number: &'static str,
    /// Constants, booleans, and symbols.
    pub constant: &'static str,
    pub property: &'static str,
    /// Attributes and preprocessor lines.
    pub attribute: &'static str,
    pub operator: &'static str,
    pub punctuation: &'static str,
    /// String escapes and regular expressions.
    pub escape: &'static str,
    pub tag: &'static str,
    /// `self`, `this`, and other special variables.
    pub special: &'static str,
    /// Headings.
    pub title: &'static str,
}

/// Picks a role's color from a scheme.
pub type Role = fn(&Scheme) -> &'static str;

/// The role each token kind takes in a scheme.
pub const ROLES: &[(&str, Role)] = &[
    ("attribute", |s| s.attribute),
    ("boolean", |s| s.constant),
    ("comment", |s| s.comment),
    ("comment.doc", |s| s.comment),
    ("constant", |s| s.constant),
    ("constructor", |s| s.kind),
    ("embedded", |s| s.text),
    ("enum", |s| s.kind),
    ("function", |s| s.function),
    ("hint", |s| s.comment),
    ("keyword", |s| s.keyword),
    ("label", |s| s.special),
    ("link_text", |s| s.function),
    ("link_uri", |s| s.string),
    ("number", |s| s.number),
    ("operator", |s| s.operator),
    ("predictive", |s| s.comment),
    ("preproc", |s| s.attribute),
    ("primary", |s| s.text),
    ("property", |s| s.property),
    ("punctuation", |s| s.punctuation),
    ("punctuation.bracket", |s| s.punctuation),
    ("punctuation.delimiter", |s| s.punctuation),
    ("punctuation.list_marker", |s| s.operator),
    ("punctuation.special", |s| s.operator),
    ("string", |s| s.string),
    ("string.escape", |s| s.escape),
    ("string.regex", |s| s.escape),
    ("string.special", |s| s.constant),
    ("string.special.symbol", |s| s.constant),
    ("tag", |s| s.tag),
    ("tag.doctype", |s| s.keyword),
    ("text.code.span", |s| s.string),
    ("text.literal", |s| s.string),
    ("title", |s| s.title),
    ("type", |s| s.kind),
    ("variable", |s| s.text),
    ("variable.special", |s| s.special),
    ("variant", |s| s.constant),
];

impl Scheme {
    /// The scheme's color for each token kind.
    pub fn colors(&self) -> BTreeMap<String, String> {
        ROLES
            .iter()
            .map(|(kind, role)| ((*kind).to_string(), role(self).to_string()))
            .collect()
    }
}

/// The scheme named `name`, if there is one. `default` is none: the theme's own colors.
pub fn find(name: &str) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|s| s.name == name)
}

/// The built-in schemes.
pub const SCHEMES: &[Scheme] = &[
    Scheme {
        name: "catppuccin-latte",
        dark: false,
        text: "#4c4f69",
        comment: "#7c7f93",
        keyword: "#8839ef",
        function: "#1e66f5",
        kind: "#df8e1d",
        string: "#40a02b",
        number: "#fe640b",
        constant: "#fe640b",
        property: "#7287fd",
        attribute: "#179299",
        operator: "#04a5e5",
        punctuation: "#7c7f93",
        escape: "#ea76cb",
        tag: "#1e66f5",
        special: "#d20f39",
        title: "#1e66f5",
    },
    Scheme {
        name: "catppuccin-mocha",
        dark: true,
        text: "#cdd6f4",
        comment: "#9399b2",
        keyword: "#cba6f7",
        function: "#89b4fa",
        kind: "#f9e2af",
        string: "#a6e3a1",
        number: "#fab387",
        constant: "#fab387",
        property: "#b4befe",
        attribute: "#94e2d5",
        operator: "#89dceb",
        punctuation: "#9399b2",
        escape: "#f5c2e7",
        tag: "#89b4fa",
        special: "#f38ba8",
        title: "#89b4fa",
    },
    Scheme {
        name: "dracula",
        dark: true,
        text: "#f8f8f2",
        comment: "#6272a4",
        keyword: "#ff79c6",
        function: "#50fa7b",
        kind: "#8be9fd",
        string: "#f1fa8c",
        number: "#bd93f9",
        constant: "#bd93f9",
        property: "#f8f8f2",
        attribute: "#50fa7b",
        operator: "#ff79c6",
        punctuation: "#f8f8f2",
        escape: "#ff5555",
        tag: "#ff79c6",
        special: "#bd93f9",
        title: "#bd93f9",
    },
    Scheme {
        name: "github-light",
        dark: false,
        text: "#24292f",
        comment: "#6e7781",
        keyword: "#cf222e",
        function: "#8250df",
        kind: "#953800",
        string: "#0a3069",
        number: "#0550ae",
        constant: "#0550ae",
        property: "#0550ae",
        attribute: "#8250df",
        operator: "#cf222e",
        punctuation: "#24292f",
        escape: "#116329",
        tag: "#116329",
        special: "#0550ae",
        title: "#0550ae",
    },
    Scheme {
        name: "gruvbox-dark",
        dark: true,
        text: "#ebdbb2",
        comment: "#928374",
        keyword: "#fb4934",
        function: "#b8bb26",
        kind: "#fabd2f",
        string: "#b8bb26",
        number: "#d3869b",
        constant: "#d3869b",
        property: "#83a598",
        attribute: "#8ec07c",
        operator: "#fe8019",
        punctuation: "#a89984",
        escape: "#fe8019",
        tag: "#83a598",
        special: "#fe8019",
        title: "#b8bb26",
    },
    Scheme {
        name: "gruvbox-light",
        dark: false,
        text: "#3c3836",
        comment: "#928374",
        keyword: "#9d0006",
        function: "#79740e",
        kind: "#b57614",
        string: "#79740e",
        number: "#8f3f71",
        constant: "#8f3f71",
        property: "#076678",
        attribute: "#427b58",
        operator: "#af3a03",
        punctuation: "#7c6f64",
        escape: "#af3a03",
        tag: "#076678",
        special: "#af3a03",
        title: "#79740e",
    },
    Scheme {
        name: "monokai",
        dark: true,
        text: "#f8f8f2",
        comment: "#75715e",
        keyword: "#f92672",
        function: "#a6e22e",
        kind: "#66d9ef",
        string: "#e6db74",
        number: "#ae81ff",
        constant: "#ae81ff",
        property: "#f8f8f2",
        attribute: "#a6e22e",
        operator: "#f92672",
        punctuation: "#f8f8f2",
        escape: "#ae81ff",
        tag: "#f92672",
        special: "#fd971f",
        title: "#a6e22e",
    },
    Scheme {
        name: "nord",
        dark: true,
        text: "#d8dee9",
        comment: "#616e88",
        keyword: "#81a1c1",
        function: "#88c0d0",
        kind: "#8fbcbb",
        string: "#a3be8c",
        number: "#b48ead",
        constant: "#b48ead",
        property: "#d8dee9",
        attribute: "#d08770",
        operator: "#81a1c1",
        punctuation: "#eceff4",
        escape: "#ebcb8b",
        tag: "#81a1c1",
        special: "#81a1c1",
        title: "#88c0d0",
    },
    Scheme {
        name: "one-dark",
        dark: true,
        text: "#abb2bf",
        comment: "#5c6370",
        keyword: "#c678dd",
        function: "#61afef",
        kind: "#e5c07b",
        string: "#98c379",
        number: "#d19a66",
        constant: "#d19a66",
        property: "#e06c75",
        attribute: "#d19a66",
        operator: "#56b6c2",
        punctuation: "#abb2bf",
        escape: "#56b6c2",
        tag: "#e06c75",
        special: "#e06c75",
        title: "#e06c75",
    },
    Scheme {
        name: "one-light",
        dark: false,
        text: "#383a42",
        comment: "#a0a1a7",
        keyword: "#a626a4",
        function: "#4078f2",
        kind: "#c18401",
        string: "#50a14f",
        number: "#986801",
        constant: "#986801",
        property: "#e45649",
        attribute: "#986801",
        operator: "#0184bc",
        punctuation: "#383a42",
        escape: "#0184bc",
        tag: "#e45649",
        special: "#e45649",
        title: "#e45649",
    },
    Scheme {
        name: "solarized-dark",
        dark: true,
        text: "#839496",
        comment: "#586e75",
        keyword: "#859900",
        function: "#268bd2",
        kind: "#b58900",
        string: "#2aa198",
        number: "#d33682",
        constant: "#2aa198",
        property: "#268bd2",
        attribute: "#cb4b16",
        operator: "#859900",
        punctuation: "#839496",
        escape: "#dc322f",
        tag: "#268bd2",
        special: "#cb4b16",
        title: "#cb4b16",
    },
    Scheme {
        name: "solarized-light",
        dark: false,
        text: "#657b83",
        comment: "#93a1a1",
        keyword: "#859900",
        function: "#268bd2",
        kind: "#b58900",
        string: "#2aa198",
        number: "#d33682",
        constant: "#2aa198",
        property: "#268bd2",
        attribute: "#cb4b16",
        operator: "#859900",
        punctuation: "#657b83",
        escape: "#dc322f",
        tag: "#268bd2",
        special: "#cb4b16",
        title: "#cb4b16",
    },
    Scheme {
        name: "tokyo-night",
        dark: true,
        text: "#c0caf5",
        comment: "#565f89",
        keyword: "#bb9af7",
        function: "#7aa2f7",
        kind: "#2ac3de",
        string: "#9ece6a",
        number: "#ff9e64",
        constant: "#ff9e64",
        property: "#73daca",
        attribute: "#e0af68",
        operator: "#89ddff",
        punctuation: "#a9b1d6",
        escape: "#bb9af7",
        tag: "#f7768e",
        special: "#f7768e",
        title: "#7aa2f7",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_color_every_kind_but_the_styles_with_colors() {
        let styles = ["emphasis", "emphasis.strong"];
        let colored: Vec<&str> = ROLES.iter().map(|(kind, _)| *kind).collect();
        let expected: Vec<&str> = super::super::SYNTAX_KINDS
            .iter()
            .copied()
            .filter(|kind| !styles.contains(kind))
            .collect();
        assert_eq!(colored, expected);
        let mut names: Vec<&str> = SCHEMES.iter().map(|s| s.name).collect();
        let sorted = {
            let mut sorted = names.clone();
            sorted.sort_unstable();
            sorted
        };
        assert_eq!(names, sorted, "listed by name");
        names.dedup();
        assert_eq!(names.len(), SCHEMES.len());
        for scheme in SCHEMES {
            for (kind, color) in scheme.colors() {
                assert!(
                    super::super::is_color(&color),
                    "{}: {kind} {color}",
                    scheme.name
                );
            }
        }
        assert!(find("default").is_none());
        assert_eq!(find("nord").map(|s| s.dark), Some(true));
    }
}
