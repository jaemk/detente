//! The app's assets: the kit's default icons, and the others it draws, which the kit leaves out
//! unless named.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

gpui::assets::icon_assets!(
    Extra,
    [
        CaseSensitive,
        CheckCheck,
        ChevronsDownUp,
        Regex,
        WholeWord,
        Circle,
        CircleDot,
        ListTree,
        LocateFixed,
        MessageSquare,
        MessageSquarePlus,
        MessageSquareWarning,
        OctagonAlert,
        Clock,
        CircleDashed,
        CircleX,
        CircleSlash,
        Lock,
        LockOpen,
        ArrowRightLeft,
        Eye,
        GitCommitHorizontal,
        GitBranch,
        GitGraph,
        Layers,
        Lightbulb,
        Link,
        ListOrdered,
        Milestone,
        Cloud,
        ArrowUp,
        ArrowUpFromLine,
        ArrowDown,
        ArrowDownUp,
        Tag,
        UserMinus,
        UserPlus,
        MessagesSquare,
        Eraser,
        FileBraces,
        FileCode,
        FileCog,
        FileImage,
        FileLock,
        FileTerminal,
        FlaskConical,
        FolderGit2,
        Highlighter,
        Columns2,
        GalleryVertical,
        Pencil,
        Reply,
        SkipForward,
        WandSparkles,
        GitMerge,
        GitPullRequestClosed,
        GitPullRequestDraft,
        GitCompare,
        GitPullRequest,
        Pilcrow,
        Settings,
        BookOpen,
        Square,
        SquareCheck,
        SquareMinus,
        X
    ]
);

/// The path of the icon for adding a reaction, which the kit has none for.
pub const SMILE_PLUS: &str = "icons/smile-plus.svg";

/// The kit's assets, with [`Extra`]'s icons and the app's own.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == SMILE_PLUS {
            let bytes = include_bytes!("../assets/icons/smile-plus.svg");
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = Extra.load(path)? {
            return Ok(Some(bytes));
        }
        gpui::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut paths = gpui::assets::Assets.list(path)?;
        paths.extend(Extra.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    /// The icons the sources in `dir` name, as their files are (`ChevronDown`: `chevron-down`).
    fn named(dir: &Path, icons: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                named(&path, icons);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for rest in text.split("IconName::").skip(1) {
                let name = rest.chars().take_while(char::is_ascii_alphanumeric);
                let mut file = String::new();
                for (i, c) in name.enumerate() {
                    if i > 0 && !c.is_ascii_lowercase() {
                        file.push('-');
                    }
                    file.push(c.to_ascii_lowercase());
                }
                icons.insert(file);
            }
        }
    }

    #[test]
    fn every_icon_drawn_loads() {
        let mut icons = BTreeSet::new();
        named(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut icons,
        );
        // Not a name: the one this test looks for.
        icons.remove("");
        assert!(
            icons.contains("layers") && icons.contains("undo-2"),
            "{icons:?}"
        );
        let gone = |icon: &&String| Assets.load(&format!("icons/{icon}.svg")).unwrap().is_none();
        let gone: Vec<_> = icons.iter().filter(gone).collect();
        assert!(gone.is_empty(), "not embedded: {gone:?}");
        assert!(Assets.load(SMILE_PLUS).unwrap().is_some());
    }
}
