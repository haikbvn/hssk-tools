use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Embedded asset key for the MoMo sponsor QR image.
pub const ASSET_SPONSOR_MOMO: &str = "hssk/sponsor/momo.png";
/// Embedded asset key for the HSSK Tools application icon.
pub const ASSET_APP_ICON: &str = "hssk/icon.png";

const MOMO_PNG: &[u8] = include_bytes!("../../../../assets/sponsor/momo.png");
const APP_ICON_PNG: &[u8] = include_bytes!("../../../../packaging/assets/icon.png");

/// Combined asset source serving embedded HSSK images plus `gpui-kit` bundled icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct HsskAssets;

impl AssetSource for HsskAssets {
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

    use super::*;

    #[test]
    fn embedded_hssk_assets_load_and_list() {
        let momo = HsskAssets.load(ASSET_SPONSOR_MOMO).unwrap();
        assert!(
            momo.as_ref()
                .is_some_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
        );

        let icon = HsskAssets.load(ASSET_APP_ICON).unwrap();
        assert!(
            icon.as_ref()
                .is_some_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
        );

        let listed = HsskAssets.list("hssk/").unwrap();
        assert!(listed.iter().any(|p| p.as_ref() == ASSET_SPONSOR_MOMO));
        assert!(listed.iter().any(|p| p.as_ref() == ASSET_APP_ICON));
    }

    #[test]
    fn extended_lucide_icons_resolve_via_all_assets() {
        let required = [
            IconName::Stethoscope,
            IconName::ShieldCheck,
            IconName::Clock,
            IconName::Table2,
            IconName::Terminal,
            IconName::Rows2,
            IconName::RotateCcw,
            IconName::Lock,
            IconName::KeyRound,
            IconName::FilePlus,
            IconName::Pencil,
            IconName::Trash,
            IconName::FileCheck,
            IconName::WandSparkles,
            IconName::Monitor,
            IconName::Sun,
            IconName::Moon,
            IconName::CircleQuestionMark,
            IconName::SlidersHorizontal,
            IconName::BookOpen,
        ];
        for icon in required {
            let path = icon.path();
            let loaded = HsskAssets.load(path.as_ref()).unwrap();
            assert!(
                loaded.as_ref().is_some_and(|b| !b.is_empty()),
                "expected SVG asset for {:?} at {path}",
                icon
            );
        }
    }
}
