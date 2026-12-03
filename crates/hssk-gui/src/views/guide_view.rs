#![allow(dead_code)]

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, relative, rems,
};
use hssk_app::{GuideSection, ModuleRegistry};
use hssk_platform::events::Language;

use crate::app::theme::recessed_bg;
use crate::components::EmptyState;
use crate::i18n::{TextKey, tr};

/// Active tab in the inline [`GuideView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GuideTab {
    #[default]
    Core,
    Module(String),
}

/// Events emitted by [`GuideView`] to the workspace shell.
#[derive(Debug, Clone)]
pub enum GuideEvent {
    TabChanged,
}

const CORE_GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Tổng quan & Sử dụng hợp lệ",
        body: "HSSK Tools đọc bảng tính Excel và thực hiện tạo, cập nhật hoặc xoá hồ sơ khám sức khoẻ trực tiếp qua HTTPS tới cổng hososuckhoe.com.vn bằng tài khoản được uỷ quyền của chính bạn.\n\nMỗi thao tác ghi thật tác động trực tiếp lên hệ thống quốc gia, vì vậy chế độ Chạy thử (Dry-run) luôn được bật mặc định và mọi yêu cầu đều chạy tuần tự có độ trễ giới hạn tốc độ.",
    },
    GuideSection {
        heading: "2 · Đăng nhập 2 bước & Chế độ ngoại tuyến",
        body: "• Nhập tên đăng nhập và mật khẩu cổng HSSK — ứng dụng gửi yêu cầu xác thực trực tiếp qua API và nhận mã OTP gửi về số điện thoại đăng ký.\n• Nhập đúng mã OTP (giữ nguyên các số 0 ở đầu nếu có). Token phiên (Bearer JWT) được lưu an toàn trong Apple Keychain (macOS) hoặc Windows Credential Manager, không bao giờ lưu vào cơ sở dữ liệu.\n• Thanh trạng thái và bộ chuyển tài khoản hiển thị cơ sở y tế (CSYT) đang hoạt động cùng thời gian hiệu lực của token.\n• Chế độ ngoại tuyến cho phép tạo Mẫu Excel và chạy Kiểm tra (Validate) mà không cần đăng nhập.",
    },
    GuideSection {
        heading: "3 · Kiểm tra ngoại tuyến (Validate)",
        body: "Bấm 'Kiểm tra' (⌘L / Ctrl+L) để rà soát toàn bộ bảng tính với 0 kết nối mạng. Chỉ những dòng có vấn đề mới xuất hiện ở bảng Kết quả: Không hợp lệ (INVALID, nhãn đỏ) sẽ bị chặn khi đẩy thật, còn Cảnh báo (WARNING, nhãn vàng) vẫn có thể gửi kèm lưu ý cần rà soát.",
    },
    GuideSection {
        heading: "4 · Chạy thử (Dry-run) & Đẩy dữ liệu thật",
        body: "• Công tắc phân đoạn Chạy thử / Gửi thật mặc định ở Chạy thử: công cụ tìm bệnh nhân và dựng payload hoàn chỉnh nhưng KHÔNG gửi yêu cầu ghi/xoá.\n• Dùng ô Giới hạn (ví dụ: 1 hoặc 2) để thử nghiệm lô nhỏ (canary test) trước khi chạy toàn bộ file.\n• Khi chuyển sang Gửi thật, dải cảnh báo đỏ PRODUCTION sẽ hiện lên và hộp thoại xác nhận luôn đặt trọng tâm mặc định ở nút Huỷ để tránh nhấn nhầm Enter.\n• Bấm 'Dừng' (⌘. / Ctrl+.) để dừng sạch sau dòng đang xử lý dở.",
    },
    GuideSection {
        heading: "5 · Sổ cái chống trùng SQLite (hssk.db) & Phục hồi PENDING_VERIFY",
        body: "• Ở chế độ Tạo mới, công cụ ghi nhận từng cặp khoá chống trùng vào sổ cái SQLite WAL cục bộ (hssk.db) theo cơ chế ghi trước (write-ahead): đánh dấu 'pending' trước khi gọi API và chỉ chuyển 'done' khi máy chủ xác nhận thành công.\n• Nếu lần chạy thật bị ngắt giữa chừng ngay lúc đang gửi, dòng bị ảnh hưởng sẽ mang trạng thái 'Cần kiểm tra lại' (PENDING_VERIFY, nhãn vàng) và tự động được bỏ qua ở các lần chạy sau.\n• Chỉ bật tuỳ chọn 'Gửi lại hàng chờ xác minh' (--retry-pending) SAU KHI bạn đã kiểm tra trực tiếp trên hososuckhoe.com.vn và chắc chắn hồ sơ đó chưa tồn tại.",
    },
    GuideSection {
        heading: "6 · Kết quả, Trình xem chi tiết hàng, Lịch sử chạy & Quyền riêng tư",
        body: "• Bấm vào một dòng trong bảng Kết quả để mở ngăn xem chi tiết (Row Detail Inspector) bên phải và dùng ⌘C / Ctrl+C để sao chép thông báo hoặc dữ liệu dòng.\n• Khi có dòng thất bại, bấm 'Mở file dòng lỗi' để mở nhanh tệp failed_rows.xlsx giữ nguyên các cột gốc kèm cột chẩn đoán 'Lỗi / Ghi chú'.\n• Mục 'Lịch sử chạy' lưu toàn bộ lịch sử thực thi trong hssk.db, cho phép mở ngay results.xlsx, failed_rows.xlsx và thư mục báo cáo.\n• 'Xuất gói hỗ trợ…' chỉ đóng gói nhật ký đã che bí mật cùng tệp ánh xạ YAML — không bao giờ đính kèm token, mật khẩu hay hssk.db.",
    },
];

const CORE_GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Overview & Authorised Use",
        body: "HSSK Tools reads patient rows from Excel workbooks and creates, updates, or deletes health-checkup records directly over HTTPS against hososuckhoe.com.vn using your own authorised account.\n\nEvery live write mutates permanent national records, so Dry-run mode is enabled by default and API requests execute strictly sequentially with rate-limit throttling.",
    },
    GuideSection {
        heading: "2 · 2-Step Sign-in & Offline Mode",
        body: "• Enter your HSSK portal username and password to trigger an SMS OTP to your registered phone.\n• Enter the OTP code (preserving any leading zeros). Your Bearer JWT is stored securely in Apple Keychain (macOS) or Windows Credential Manager — never in SQLite.\n• The status bar and account switcher display your active health facility (CSYT) and live token TTL countdown.\n• Offline mode lets you generate Excel Templates and run offline Validation without signing in.",
    },
    GuideSection {
        heading: "3 · Offline Validation",
        body: "Click 'Validate' (⌘L / Ctrl+L) to inspect the full spreadsheet with zero network calls. Only problematic rows appear in Results: INVALID (red) blocks live submission until fixed, while WARNING (amber) flags cautions to review.",
    },
    GuideSection {
        heading: "4 · Dry-run & Live Push",
        body: "• The segmented Dry-run / Live switch defaults to Dry-run: patients are resolved and payloads are assembled without sending writes.\n• Use Limit (e.g. 1 or 2) for a small canary test before pushing the full workbook.\n• Switching to Live reveals a red PRODUCTION warning banner, and the confirmation dialog keeps initial focus locked on Cancel so an accidental Enter never fires live writes.\n• Click 'Stop' (⌘. / Ctrl+.) to halt cleanly after the in-flight row.",
    },
    GuideSection {
        heading: "5 · SQLite Write-Ahead Ledger (hssk.db) & PENDING_VERIFY Recovery",
        body: "• Create mode records each deduplication key in the local SQLite WAL ledger (hssk.db) using write-ahead semantics: rows are marked 'pending' before the API call and 'done' only on confirmed server success.\n• If a live push is interrupted mid-flight, affected rows show 'Needs verification' (PENDING_VERIFY, amber badge) and are skipped automatically on subsequent runs.\n• Only enable 'Retry pending verification' (--retry-pending) AFTER checking hososuckhoe.com.vn to confirm those records were not already created.",
    },
    GuideSection {
        heading: "6 · Results, Row Inspector, Run History, Failed Rows & Privacy",
        body: "• Select any row in Results to open the Row Detail Inspector side drawer and press ⌘C / Ctrl+C to copy messages or row data.\n• When rows fail, click 'Open failed rows' to open failed_rows.xlsx containing your original columns plus the 'Lỗi / Ghi chú' diagnostic column.\n• Run History ('Lịch sử chạy') is powered by hssk.db with one-click shortcuts to results.xlsx, failed_rows.xlsx, and the run folder.\n• 'Export support bundle…' archives secret-redacted logs and YAML mapping files only — never tokens, credentials, or hssk.db.",
    },
];

/// Return the bilingual App-Wide Core Guide sections.
pub fn core_guide_sections(lang: Language) -> &'static [GuideSection] {
    match lang {
        Language::Vi => CORE_GUIDE_VI,
        Language::En => CORE_GUIDE_EN,
    }
}

/// Resolve a display label for a [`GuideTab`].
pub fn guide_tab_label(lang: Language, registry: &ModuleRegistry, tab: &GuideTab) -> String {
    match tab {
        GuideTab::Core => tr(lang, TextKey::GuideTabCore).to_string(),
        GuideTab::Module(mid) => registry
            .get(mid)
            .map(|m| m.display_name(lang).to_string())
            .unwrap_or_else(|| mid.clone()),
    }
}

/// Inline Linear-style User Guide view combining the App-Wide Core Guide and per-module guides.
pub struct GuideView {
    lang: Language,
    registry: ModuleRegistry,
    active_tab: GuideTab,
}

impl EventEmitter<GuideEvent> for GuideView {}

impl GuideView {
    pub fn new(lang: Language, registry: ModuleRegistry, _cx: &mut Context<Self>) -> Self {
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
            GuideTab::Module(mid) => self
                .registry
                .get(mid)
                .map(|m| m.user_guide(self.lang))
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

        let modules = self.registry.list();
        let mut tab_targets: Vec<GuideTab> = Vec::with_capacity(1 + modules.len());
        tab_targets.push(GuideTab::Core);
        for module in &modules {
            tab_targets.push(GuideTab::Module(module.id().to_string()));
        }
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
            }))
            .child(Tab::new().label(tr(lang, TextKey::GuideTabCore)));
        for module in &modules {
            tab_bar = tab_bar.child(Tab::new().label(module.display_name(lang)));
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
    use super::*;

    #[test]
    fn core_guide_has_six_bilingual_v2_sections_without_obsolete_terms() {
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

            for forbidden in ["playwright", "chromium", "polar", "ledger.jsonl"] {
                assert!(
                    !combined.contains(forbidden),
                    "obsolete term '{forbidden}' found in core guide for {lang:?}"
                );
            }
            for required in ["hssk.db", "otp", "pending_verify", "failed_rows.xlsx"] {
                assert!(
                    combined.contains(required),
                    "expected term '{required}' missing from core guide for {lang:?}"
                );
            }
        }
    }

    #[test]
    fn guide_tab_label_resolves_core_and_registered_modules_in_vi_and_en() {
        let registry = ModuleRegistry::with_builtin_modules();

        assert_eq!(
            guide_tab_label(Language::Vi, &registry, &GuideTab::Core),
            tr(Language::Vi, TextKey::GuideTabCore)
        );
        assert_eq!(
            guide_tab_label(Language::En, &registry, &GuideTab::Core),
            tr(Language::En, TextKey::GuideTabCore)
        );

        let hc = GuideTab::Module("health-checkup".to_string());
        assert_eq!(
            guide_tab_label(Language::Vi, &registry, &hc),
            "Kết quả khám sức khỏe"
        );
        assert_eq!(
            guide_tab_label(Language::En, &registry, &hc),
            "Health Checkup Results"
        );

        let unknown = GuideTab::Module("custom-tool".to_string());
        assert_eq!(
            guide_tab_label(Language::En, &registry, &unknown),
            "custom-tool"
        );
    }
}
