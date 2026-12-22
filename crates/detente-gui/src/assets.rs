//! The app's assets: the kit's default icons, and the others it draws, which the kit leaves out
//! unless named.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

gpui::assets::icon_assets!(
    Extra,
    [
        CheckCheck,
        ChevronsDownUp,
        Circle,
        CircleDot,
        ListTree,
        LocateFixed,
        MessageSquare,
        MessageSquarePlus,
        Clock,
        CircleDashed,
        CircleX,
        Eye,
        GitCommitHorizontal,
        GitBranch,
        GitGraph,
        Cloud,
        ArrowUp,
        ArrowDown,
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
    use gpui::assets::IconName;

    use super::*;

    #[test]
    fn every_icon_drawn_loads() {
        let drawn = [
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::ChevronsDownUp,
            IconName::ChevronsUpDown,
            IconName::Circle,
            IconName::CircleDot,
            IconName::ListTree,
            IconName::EyeOff,
            IconName::Search,
            IconName::CircleCheck,
            IconName::Columns2,
            IconName::GalleryVertical,
            IconName::ArrowRight,
            IconName::FileText,
            IconName::GitMerge,
            IconName::GitPullRequestClosed,
            IconName::GitPullRequestDraft,
            IconName::MessageSquare,
            IconName::MessagesSquare,
            IconName::Eraser,
            IconName::ExternalLink,
            IconName::File,
            IconName::FileBraces,
            IconName::FileCode,
            IconName::FileCog,
            IconName::FileImage,
            IconName::FileLock,
            IconName::FileTerminal,
            IconName::FileText,
            IconName::Folder,
            IconName::FolderOpen,
            IconName::GitCompare,
            IconName::GitPullRequest,
            IconName::PanelLeftClose,
            IconName::PanelLeftOpen,
            IconName::PanelRightClose,
            IconName::PanelRightOpen,
            IconName::RefreshCw,
            IconName::Ban,
            IconName::Check,
            IconName::CheckCheck,
            IconName::Pencil,
            IconName::Reply,
            IconName::MessageSquarePlus,
            IconName::ChevronLeft,
            IconName::Plus,
            IconName::Clock,
            IconName::CircleDashed,
            IconName::CircleX,
            IconName::Eye,
            IconName::GitCommitHorizontal,
            IconName::GitBranch,
            IconName::GitGraph,
            IconName::Cloud,
            IconName::ArrowUp,
            IconName::ArrowDown,
            IconName::Tag,
            IconName::UserMinus,
            IconName::UserPlus,
            IconName::MessageSquare,
            IconName::ChevronsUpDown,
            IconName::Play,
            IconName::SkipForward,
            IconName::TriangleAlert,
            IconName::Undo2,
            IconName::WandSparkles,
            IconName::X,
            IconName::Pilcrow,
            IconName::ArrowUp,
            IconName::Settings,
            IconName::BookOpen,
            IconName::Square,
            IconName::SquareCheck,
            IconName::SquareMinus,
        ];
        for icon in drawn {
            let path = icon.path();
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
        assert!(Assets.load(SMILE_PLUS).unwrap().is_some());
    }
}
