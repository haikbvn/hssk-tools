use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Embedded asset key for the MoMo sponsor QR image.
pub const ASSET_SPONSOR_MOMO: &str = "nexa/sponsor/momo.png";
/// Embedded asset key for the Nexa application icon.
pub const ASSET_APP_ICON: &str = "nexa/icon.png";

const MOMO_PNG: &[u8] = include_bytes!("../../../../assets/sponsor/momo.png");
const APP_ICON_PNG: &[u8] = include_bytes!("../../../../packaging/assets/icon.png");

/// Combined asset source serving embedded Nexa images plus `gpui-kit` bundled icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct NexaAssets;

impl AssetSource for NexaAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            ASSET_SPONSOR_MOMO => Ok(Some(Cow::Borrowed(MOMO_PNG))),
            ASSET_APP_ICON => Ok(Some(Cow::Borrowed(APP_ICON_PNG))),
            other => gpui_kit::assets::AllAssets.load(other),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = gpui_kit::assets::AllAssets.list(path)?;
        for embedded in [ASSET_SPONSOR_MOMO, ASSET_APP_ICON] {
            if embedded.starts_with(path) {
                out.push(SharedString::from(embedded));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;
    use nexa_sdk::ToolIcon;

    use super::*;
    use crate::shared::components::nav_rail::tool_icon_to_icon_name;

    #[test]
    fn embedded_nexa_assets_load_and_list() {
        let momo = NexaAssets.load(ASSET_SPONSOR_MOMO).unwrap();
        assert!(
            momo.as_ref()
                .is_some_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
        );

        let icon = NexaAssets.load(ASSET_APP_ICON).unwrap();
        assert!(
            icon.as_ref()
                .is_some_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
        );

        let listed = NexaAssets.list("nexa/").unwrap();
        assert!(listed.iter().any(|p| p.as_ref() == ASSET_SPONSOR_MOMO));
        assert!(listed.iter().any(|p| p.as_ref() == ASSET_APP_ICON));
    }

    #[test]
    fn extended_lucide_icons_and_tool_icons_resolve_via_all_assets() {
        let required = [
            IconName::Stethoscope,
            IconName::ShieldCheck,
            IconName::Clock,
            IconName::Table,
            IconName::Table2,
            IconName::Terminal,
            IconName::Rows2,
            IconName::RotateCcw,
            IconName::Lock,
            IconName::KeyRound,
            IconName::FilePlus,
            IconName::FileSpreadsheet,
            IconName::FileText,
            IconName::FileCheck,
            IconName::FolderOpen,
            IconName::Download,
            IconName::Globe,
            IconName::Pencil,
            IconName::Trash,
            IconName::WandSparkles,
            IconName::Monitor,
            IconName::Sun,
            IconName::Moon,
            IconName::CircleQuestionMark,
            IconName::SlidersHorizontal,
            IconName::BookOpen,
            IconName::Blocks,
            IconName::Pin,
            IconName::PinOff,
            IconName::Ellipsis,
        ];
        for icon in required {
            let path = icon.path();
            let loaded = NexaAssets.load(path.as_ref()).unwrap();
            assert!(
                loaded.as_ref().is_some_and(|b| !b.is_empty()),
                "expected SVG asset for {:?} at {path}",
                icon
            );
        }

        let all_tool_icons = [
            ToolIcon::Stethoscope,
            ToolIcon::FileSpreadsheet,
            ToolIcon::FileText,
            ToolIcon::FileCheck,
            ToolIcon::FolderOpen,
            ToolIcon::WandSparkles,
            ToolIcon::Download,
            ToolIcon::Globe,
            ToolIcon::SlidersHorizontal,
            ToolIcon::Terminal,
            ToolIcon::Table,
            ToolIcon::ShieldCheck,
        ];
        for tool_icon in all_tool_icons {
            let mapped = tool_icon_to_icon_name(tool_icon);
            let path = mapped.path();
            let loaded = NexaAssets.load(path.as_ref()).unwrap();
            assert!(
                loaded.as_ref().is_some_and(|b| !b.is_empty()),
                "expected SVG asset for ToolIcon::{:?} -> {:?} at {path}",
                tool_icon,
                mapped
            );
        }
    }
}
