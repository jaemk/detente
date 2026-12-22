//! The language a file is in.

use std::path::Path;

/// The language of file `path` holding `text`, when one is known: by the file's name, else its
/// extension, else the program its `#!` line runs. Its name is the one the app's highlighter
/// has for it.
pub fn language_for(path: &Path, text: &str) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    match name {
        "Makefile" | "makefile" | "GNUmakefile" => return Some("make"),
        "CMakeLists.txt" => return Some("cmake"),
        "Gemfile" | "Rakefile" | "Podfile" | "Brewfile" => return Some("ruby"),
        ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zshenv" => return Some("bash"),
        "Cargo.lock" | "poetry.lock" | "uv.lock" => return Some("toml"),
        "composer.lock" | "Pipfile.lock" | "flake.lock" => return Some("json"),
        _ => {}
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    Some(match ext {
        "rs" => "rust",
        "py" | "pyi" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" => "cpp",
        "cs" => "csharp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "scala" | "sc" | "sbt" => "scala",
        "swift" => "swift",
        "rb" | "rake" | "gemspec" => "ruby",
        "php" => "php",
        "lua" => "lua",
        "zig" => "zig",
        "ex" | "exs" => "elixir",
        "sql" => "sql",
        "graphql" | "gql" => "graphql",
        "proto" => "proto",
        "mk" => "make",
        "cmake" => "cmake",
        "diff" | "patch" => "diff",
        "sh" | "bash" | "zsh" => "bash",
        "json" | "jsonc" | "ipynb" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" | "mdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        _ => return shebang_language(text),
    })
}

/// The language a script's `#!` line names, e.g. `#!/usr/bin/env python3` is Python.
fn shebang_language(text: &str) -> Option<&'static str> {
    let line = text.lines().next()?.strip_prefix("#!")?;
    let mut words = line.split_whitespace();
    let mut program = words.next()?.rsplit('/').next()?;
    if program == "env" {
        program = words.find(|w| !w.starts_with('-') && !w.contains('='))?;
    }
    let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(match program {
        "sh" | "bash" | "zsh" | "dash" | "ksh" => "bash",
        "python" => "python",
        "node" | "deno" | "bun" => "javascript",
        "ruby" => "ruby",
        "php" => "php",
        "lua" => "lua",
        "elixir" => "elixir",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_known_by_their_shebang() {
        let of = |text| language_for(Path::new("bin/tool"), text);
        assert_eq!(of("#!/bin/sh\necho"), Some("bash"));
        assert_eq!(of("#!/usr/bin/env python3\n"), Some("python"));
        assert_eq!(of("#!/usr/bin/env -S node --harmony\n"), Some("javascript"));
        assert_eq!(of("#!/usr/bin/ruby2.7 -w\n"), Some("ruby"));
        assert_eq!(of("#!/usr/bin/env perl\n"), None);
        assert_eq!(of("echo\n"), None);
        // The name wins over the line.
        assert_eq!(language_for(Path::new("a.rs"), "#!/bin/sh"), Some("rust"));
    }
}
