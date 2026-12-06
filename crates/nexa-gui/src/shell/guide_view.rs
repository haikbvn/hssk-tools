#![allow(dead_code)]

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, relative, rems,
};
use nexa_app::ToolRegistry;
use nexa_platform::events::Language;
use nexa_sdk::GuideSection;

use crate::i18n::{TextKey, tr};
use crate::shared::components::EmptyState;
use crate::shared::theme::recessed_bg;

/// Active tab in the inline [`GuideView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GuideTab {
    #[default]
    Core,
    Tool {
        tool_id: String,
        workflow_id: Option<String>,
    },
}

/// Events emitted by [`GuideView`] to the workspace shell.
#[derive(Debug, Clone)]
pub enum GuideEvent {
    TabChanged,
}

const CORE_GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Tổng quan không gian làm việc Nexa",
        body: "Nexa là bộ công cụ máy tính để bàn dạng mô-đun kết hợp các tiện ích xử lý tệp ngoại tuyến và các công cụ tích hợp cổng dịch vụ bên ngoài trong cùng một không gian làm việc.\n\nSau khi chấp nhận điều khoản lần đầu, Nexa mở thẳng vào không gian làm việc chính. Bạn có thể chuyển đổi nhanh giữa các công cụ, lịch sử chạy, cài đặt và hướng dẫn qua thanh điều hướng bên trái hoặc các thẻ trên thanh tiêu đề.",
    },
    GuideSection {
        heading: "2 · Công cụ ngoại tuyến & Xác thực theo từng cổng",
        body: "• Các công cụ ngoại tuyến chạy hoàn toàn cục bộ trên tệp bạn chọn mà không cần đăng nhập hay kết nối mạng.\n• Các công cụ tích hợp cổng dịch vụ chỉ yêu cầu đăng nhập khi bạn cần gửi dữ liệu trực tiếp hoặc tra cứu trực tuyến — hộp thoại đăng nhập được mở ngay trong công cụ mà không làm mất các thẻ hay tệp đang mở.\n• Thông tin xác thực và token phiên được lưu cô lập theo từng nhà cung cấp trong Apple Keychain (macOS) hoặc Windows Credential Manager, không bao giờ lưu vào cơ sở dữ liệu.",
    },
    GuideSection {
        heading: "3 · Kiểm tra ngoại tuyến (Validate)",
        body: "Với các công cụ xử lý bảng tính và lô dữ liệu, bấm 'Kiểm tra' (⌘L / Ctrl+L) để rà soát toàn bộ dữ liệu với 0 kết nối mạng. Các dòng không hợp lệ (INVALID) sẽ được chỉ rõ lỗi để sửa trước khi đẩy thật, còn Cảnh báo (WARNING) đánh dấu những mục cần lưu ý.",
    },
    GuideSection {
        heading: "4 · Chạy thử (Dry-run) & Đẩy dữ liệu thật",
        body: "• Mọi công cụ ghi dữ liệu lên cổng ngoài đều mặc định ở chế độ Chạy thử (Dry-run) và chạy tuần tự có độ trễ giới hạn tốc độ.\n• Hãy dùng Giới hạn dòng (canary test, ví dụ 1 hoặc 2 dòng) để kiểm tra kết quả trước khi chạy toàn bộ tệp.\n• Khi chuyển sang Gửi thật, hộp thoại xác nhận luôn đặt trọng tâm mặc định ở nút Huỷ để tránh nhấn nhầm Enter. Bấm 'Dừng' (⌘. / Ctrl+.) để dừng an toàn sau dòng đang xử lý.",
    },
    GuideSection {
        heading: "5 · Sổ cái chống trùng SQLite (nexa.db) & Phục hồi PENDING_VERIFY",
        body: "• Các công cụ tạo mới bản ghi sử dụng sổ cái SQLite WAL cục bộ (nexa.db) theo cơ chế ghi trước (write-ahead): đánh dấu 'pending' trước khi gọi API và chỉ chuyển 'done' khi máy chủ xác nhận thành công.\n• Nếu lần chạy thật bị ngắt giữa chừng, dòng bị ảnh hưởng sẽ mang trạng thái 'Cần kiểm tra lại' (PENDING_VERIFY) và tự động được bỏ qua ở các lần chạy sau để tránh tạo trùng.\n• Chỉ bật tuỳ chọn gửi lại hàng chờ xác minh SAU KHI bạn đã kiểm tra trực tiếp trên hệ thống đích và chắc chắn bản ghi chưa tồn tại.",
    },
    GuideSection {
        heading: "6 · Lịch sử chạy đa công cụ, Dòng lỗi & Gói hỗ trợ",
        body: "• Mục 'Lịch sử chạy' tổng hợp các lượt thực thi của mọi công cụ từ nexa.db, cho phép lọc theo công cụ, chế độ và tìm kiếm nhanh.\n• Khi có dòng thất bại, bấm 'Mở file dòng lỗi' để xem failed_rows.xlsx kèm cột chẩn đoán hoặc nạp lại ngay vào công cụ sở hữu để sửa và chạy lại.\n• 'Xuất gói hỗ trợ…' chỉ đóng gói nhật ký đã che bí mật và cấu hình YAML — không bao giờ đính kèm secrets/ hay nexa.db.",
    },
];

const CORE_GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Nexa Workspace Overview",
        body: "Nexa is a modular desktop toolkit combining offline file utilities and external portal integrations inside one workspace.\n\nAfter first-run terms acceptance, Nexa launches straight into the workspace. Switch between tools, cross-tool run history, settings, and guides from the left sidebar or titlebar tabs.",
    },
    GuideSection {
        heading: "2 · Offline Utilities & Scoped Portal Sign-in",
        body: "• Offline utilities run strictly locally on your chosen files with zero sign-in or network calls.\n• Portal integration tools request sign-in on demand via a tool-scoped modal dialog when live writes or online lookups are needed, preserving your open tabs and loaded files.\n• Session tokens and provider secrets are stored per provider in Apple Keychain (macOS) or Windows Credential Manager — never in SQLite.",
    },
    GuideSection {
        heading: "3 · Offline Validation",
        body: "For spreadsheet and batch tools, press 'Validate' (⌘L / Ctrl+L) to inspect the workbook with zero network calls. INVALID rows block live submission until fixed, while WARNING rows highlight items to review.",
    },
    GuideSection {
        heading: "4 · Dry-run Default & Live Execution",
        body: "• Portal write tools default to Dry-run mode and execute API requests strictly sequentially with rate-limit throttling.\n• Use a small row Limit (e.g. 1 or 2) as a canary test before committing the full workbook.\n• Switching to Live requires confirmation with initial focus locked on Cancel so an accidental Enter never fires live writes. Press 'Stop' (⌘. / Ctrl+.) to halt cleanly after the in-flight item.",
    },
    GuideSection {
        heading: "5 · SQLite Write-Ahead Ledger (nexa.db) & PENDING_VERIFY Recovery",
        body: "• Create workflows track each deduplication key in the local SQLite WAL database (nexa.db) using write-ahead semantics: entries are marked 'pending' before the API call and 'done' only on confirmed success.\n• If a live push is interrupted mid-flight, affected rows show PENDING_VERIFY and are automatically skipped on subsequent runs to prevent duplicates.\n• Only enable retry-pending AFTER checking the target portal to confirm those records were not already created.",
    },
    GuideSection {
        heading: "6 · Cross-Tool Run History, Failed Rows & Support Bundles",
        body: "• Run History aggregates runs across all tools from nexa.db with tool/mode filters and live search.\n• When rows fail, open failed_rows.xlsx with diagnostic notes or load it directly back into the owning tool for retry.\n• 'Export support bundle…' archives secret-redacted logs and YAML config files only — never secrets/ or nexa.db.",
    },
];

/// Return the bilingual Nexa Core Guide sections.
pub fn core_guide_sections(lang: Language) -> &'static [GuideSection] {
    match lang {
        Language::Vi => CORE_GUIDE_VI,
        Language::En => CORE_GUIDE_EN,
    }
}

/// Build the ordered list of `(GuideTab, label)` entries for Core + every registered [`NexaTool`]
/// and its [`WorkflowDescriptor`]s.
pub fn build_guide_tabs(lang: Language, registry: &ToolRegistry) -> Vec<(GuideTab, String)> {
    let mut tabs = vec![(GuideTab::Core, tr(lang, TextKey::GuideTabCore).to_string())];
    for tool in registry.list() {
        let tool_id = tool.descriptor().id.to_string();
        tabs.push((
            GuideTab::Tool {
                tool_id: tool_id.clone(),
                workflow_id: None,
            },
            tool.display_name(lang).to_string(),
        ));
        for workflow in tool.workflows(lang) {
            tabs.push((
                GuideTab::Tool {
                    tool_id: tool_id.clone(),
                    workflow_id: Some(workflow.id),
                },
                workflow.display_name,
            ));
        }
    }
    tabs
}

/// Resolve a display label for a [`GuideTab`].
pub fn guide_tab_label(lang: Language, registry: &ToolRegistry, tab: &GuideTab) -> String {
    match tab {
        GuideTab::Core => tr(lang, TextKey::GuideTabCore).to_string(),
        GuideTab::Tool {
            tool_id,
            workflow_id: None,
        } => registry
            .get(tool_id)
            .map(|t| t.display_name(lang).to_string())
            .unwrap_or_else(|| tool_id.clone()),
        GuideTab::Tool {
            tool_id,
            workflow_id: Some(wf_id),
        } => registry
            .get(tool_id)
            .and_then(|t| {
                t.workflows(lang)
                    .into_iter()
                    .find(|w| w.id == *wf_id)
                    .map(|w| w.display_name)
            })
            .unwrap_or_else(|| wf_id.clone()),
    }
}

/// Inline Linear-style User Guide view combining the Nexa Core Guide and dynamic tabs per
/// registered [`NexaTool`] and its [`WorkflowDescriptor`]s.
pub struct GuideView {
    lang: Language,
    registry: ToolRegistry,
    active_tab: GuideTab,
}

impl EventEmitter<GuideEvent> for GuideView {}

impl GuideView {
    pub fn new(lang: Language, registry: ToolRegistry, _cx: &mut Context<Self>) -> Self {
        Self {
            lang,
            registry,
            active_tab: GuideTab::Core,
        }
    }

    pub fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            cx.notify();
        }
    }

    pub fn select_tab(&mut self, tab: GuideTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            cx.emit(GuideEvent::TabChanged);
            cx.notify();
        }
    }

    pub fn active_tab(&self) -> &GuideTab {
        &self.active_tab
    }

    pub fn active_tab_label(&self) -> String {
        guide_tab_label(self.lang, &self.registry, &self.active_tab)
    }

    fn active_sections(&self) -> &'static [GuideSection] {
        match &self.active_tab {
            GuideTab::Core => core_guide_sections(self.lang),
            GuideTab::Tool {
                tool_id,
                workflow_id: None,
            } => self
                .registry
                .get(tool_id)
                .map(|t| t.user_guide(self.lang))
                .unwrap_or(&[]),
            GuideTab::Tool {
                tool_id,
                workflow_id: Some(wf_id),
            } => self
                .registry
                .get(tool_id)
                .map(|t| t.workflow_guide(wf_id, self.lang))
                .unwrap_or(&[]),
        }
    }
}

impl Render for GuideView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let recessed = recessed_bg(theme);
        let border = theme.border;
        let radius_lg = theme.radius_tokens().lg;

        let tabs_with_labels = build_guide_tabs(lang, &self.registry);
        let tab_targets: Vec<GuideTab> = tabs_with_labels.iter().map(|(t, _)| t.clone()).collect();
        let selected_index = tab_targets
            .iter()
            .position(|t| t == &self.active_tab)
            .unwrap_or(0);

        let mut tab_bar = TabBar::new("guide-tabs")
            .underline()
            .with_size(Size::Small)
            .w_full()
            .px_4()
            .selected_index(selected_index)
            .on_click(cx.listener(move |this, idx: &usize, _window, cx| {
                if let Some(target) = tab_targets.get(*idx) {
                    this.select_tab(target.clone(), cx);
                }
            }));
        for (_, label) in tabs_with_labels {
            tab_bar = tab_bar.child(Tab::new().label(label));
        }

        let sections = self.active_sections();
        let body_inner = if sections.is_empty() {
            v_flex()
                .w_full()
                .max_w(rems(47.5))
                .mx_auto()
                .min_h_64()
                .child(EmptyState::new(
                    IconName::BookOpen,
                    tr(lang, TextKey::GuideEmptyTool),
                ))
        } else {
            v_flex()
                .w_full()
                .max_w(rems(47.5))
                .mx_auto()
                .gap_3()
                .children(sections.iter().map(|sec| {
                    v_flex()
                        .w_full()
                        .p_4()
                        .gap_2()
                        .rounded(radius_lg)
                        .border_1()
                        .border_color(border)
                        .bg(recessed)
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.primary)
                                .child(sec.heading),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(relative(1.65))
                                .text_color(theme.foreground)
                                .child(sec.body),
                        )
                }))
        };

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(theme.popover)
            // Band 1: Icon + Title + Subtitle
            .child(
                h_flex()
                    .h_10()
                    .flex_shrink_0()
                    .px_4()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Icon::new(IconName::BookOpen)
                            .with_size(Size::Small)
                            .text_color(theme.primary),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(tr(lang, TextKey::GuideTitle)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::GuideSubtitle)),
                    ),
            )
            // Band 2: Underline TabBar (owns its bottom hairline)
            .child(tab_bar)
            // Body (padding on inner wrapper so scrollbar sits flush on right edge)
            .child(
                div()
                    .id("guide-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(div().px_6().py_5().child(body_inner)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nexa_sdk::{
        AuthRequirement, NexaTool, ToolCapabilities, ToolCategory, ToolDescriptor, ToolIcon,
        WorkflowDescriptor,
    };

    use super::*;

    struct MockGuideTool;

    impl NexaTool for MockGuideTool {
        fn descriptor(&self) -> ToolDescriptor {
            ToolDescriptor {
                id: "pdf-merge",
                cli_command: "pdf-merge",
                category: ToolCategory::LocalUtilities,
                icon: ToolIcon::FileText,
                auth: AuthRequirement::None,
                capabilities: ToolCapabilities {
                    runs_offline: true,
                    uses_network: false,
                    supports_batch_jobs: false,
                    records_run_history: false,
                    has_cli: true,
                    has_gui: true,
                },
            }
        }

        fn display_name(&self, lang: Language) -> &'static str {
            match lang {
                Language::Vi => "Ghép PDF",
                Language::En => "PDF Merger",
            }
        }

        fn description(&self, _lang: Language) -> &'static str {
            "Merge PDF files locally"
        }

        fn workflows(&self, lang: Language) -> Vec<WorkflowDescriptor> {
            vec![WorkflowDescriptor {
                id: "combine".to_string(),
                display_name: match lang {
                    Language::Vi => "Gộp tài liệu".to_string(),
                    Language::En => "Combine Documents".to_string(),
                },
                description: String::new(),
                icon: ToolIcon::FileText,
            }]
        }
    }

    #[test]
    fn core_guide_has_six_bilingual_nexa_sections_without_obsolete_terms() {
        for lang in [Language::Vi, Language::En] {
            let sections = core_guide_sections(lang);
            assert_eq!(
                sections.len(),
                6,
                "expected 6 core guide sections for {lang:?}"
            );

            let combined = sections
                .iter()
                .map(|s| format!("{}\n{}", s.heading, s.body))
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();

            for forbidden in [
                "playwright",
                "chromium",
                "polar",
                "ledger.jsonl",
                "hssk.db",
                "hssk tools",
            ] {
                assert!(
                    !combined.contains(forbidden),
                    "obsolete term '{forbidden}' found in core guide for {lang:?}"
                );
            }
            for required in ["nexa", "nexa.db", "pending_verify", "failed_rows.xlsx"] {
                assert!(
                    combined.contains(required),
                    "expected term '{required}' missing from core guide for {lang:?}"
                );
            }
        }
    }

    #[test]
    fn guide_tabs_include_core_tools_and_workflows_dynamically() {
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(MockGuideTool));

        let vi_tabs = build_guide_tabs(Language::Vi, &registry);
        assert_eq!(vi_tabs.len(), 3);
        assert_eq!(vi_tabs[0].0, GuideTab::Core);
        assert_eq!(
            vi_tabs[1],
            (
                GuideTab::Tool {
                    tool_id: "pdf-merge".to_string(),
                    workflow_id: None,
                },
                "Ghép PDF".to_string()
            )
        );
        assert_eq!(
            vi_tabs[2],
            (
                GuideTab::Tool {
                    tool_id: "pdf-merge".to_string(),
                    workflow_id: Some("combine".to_string()),
                },
                "Gộp tài liệu".to_string()
            )
        );

        assert_eq!(
            guide_tab_label(
                Language::En,
                &registry,
                &GuideTab::Tool {
                    tool_id: "pdf-merge".to_string(),
                    workflow_id: Some("combine".to_string()),
                }
            ),
            "Combine Documents"
        );
        assert_eq!(
            guide_tab_label(
                Language::En,
                &registry,
                &GuideTab::Tool {
                    tool_id: "unknown".to_string(),
                    workflow_id: None,
                }
            ),
            "unknown"
        );
    }
}
