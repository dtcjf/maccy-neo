use clip_core::ThemeMode;
use gpui::{Rgba, WindowAppearance, rgb, rgba};

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub drawer_bg: Rgba,
    pub drawer_border: Rgba,
    pub surface_bg: Rgba,
    pub modal_bg: Rgba,
    pub card_bg: Rgba,
    pub card_border: Rgba,
    pub card_selected_border: Rgba,
    pub card_footer_bg: Rgba,
    pub card_footer_solid: Rgba,
    pub card_alias_solid: Rgba,
    pub code_bg: Rgba,
    pub image_matte_bg: Rgba,
    pub pill_bg: Rgba,
    pub pill_hover_bg: Rgba,
    pub divider: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_soft: Rgba,
    pub accent_text: Rgba,
    pub danger: Rgba,
    pub danger_soft: Rgba,
    pub success: Rgba,
    pub success_soft: Rgba,
    // Syntax highlighting tokens
    pub syn_keyword: Rgba,
    pub syn_string: Rgba,
    pub syn_comment: Rgba,
    pub syn_number: Rgba,
    pub syn_type: Rgba,
    pub syn_key: Rgba,
}

impl ThemePalette {
    pub fn resolve(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => !matches!(
                appearance,
                WindowAppearance::Light | WindowAppearance::VibrantLight
            ),
        };
        if dark { Self::dark() } else { Self::light() }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            drawer_bg: rgba(0x14171FE6),
            drawer_border: rgba(0xFFFFFF28),
            surface_bg: rgba(0x131720F5),
            modal_bg: rgb(0x1B202C),
            card_bg: rgb(0x1E222B),
            card_border: rgb(0x343A47),
            card_selected_border: rgb(0x60A5FA),
            card_footer_bg: rgba(0x00000038),
            card_footer_solid: rgb(0x171A21),
            card_alias_solid: rgb(0x25324B),
            code_bg: rgb(0x12161F),
            image_matte_bg: rgb(0x10131A),
            pill_bg: rgba(0xFFFFFF14),
            pill_hover_bg: rgba(0xFFFFFF24),
            divider: rgba(0xFFFFFF1A),
            text_primary: rgb(0xF8FAFC),
            text_secondary: rgb(0xCBD5E1),
            text_muted: rgb(0x94A3B8),
            accent: rgb(0x3B82F6),
            accent_hover: rgb(0x2563EB),
            accent_soft: rgba(0x3B82F644),
            accent_text: rgb(0x93C5FD),
            danger: rgb(0xF87171),
            danger_soft: rgba(0xEF444430),
            success: rgb(0x34D399),
            success_soft: rgba(0x10B98130),
            syn_keyword: rgb(0xC084FC),
            syn_string: rgb(0x86EFAC),
            syn_comment: rgb(0x64748B),
            syn_number: rgb(0xFBBF24),
            syn_type: rgb(0x38BDF8),
            syn_key: rgb(0x93C5FD),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            drawer_bg: rgba(0xF4F6FAEE),
            drawer_border: rgba(0x0F172A1E),
            surface_bg: rgba(0xF8FAFCF7),
            modal_bg: rgb(0xFFFFFF),
            card_bg: rgb(0xFFFFFF),
            card_border: rgb(0xCBD5E1),
            card_selected_border: rgb(0x2563EB),
            card_footer_bg: rgba(0x0F172A0A),
            card_footer_solid: rgb(0xF6F8FA),
            card_alias_solid: rgb(0xE8F0FE),
            code_bg: rgb(0xF1F5F9),
            image_matte_bg: rgb(0xE2E8F0),
            pill_bg: rgba(0x0F172A0E),
            pill_hover_bg: rgba(0x0F172A1C),
            divider: rgba(0x0F172A16),
            text_primary: rgb(0x0F172A),
            text_secondary: rgb(0x334155),
            text_muted: rgb(0x64748B),
            accent: rgb(0x2563EB),
            accent_hover: rgb(0x1D4ED8),
            accent_soft: rgba(0x2563EB26),
            accent_text: rgb(0x1D4ED8),
            danger: rgb(0xDC2626),
            danger_soft: rgba(0xDC26261E),
            success: rgb(0x059669),
            success_soft: rgba(0x0596691E),
            syn_keyword: rgb(0x7C3AED),
            syn_string: rgb(0x15803D),
            syn_comment: rgb(0x94A3B8),
            syn_number: rgb(0xB45309),
            syn_type: rgb(0x0369A1),
            syn_key: rgb(0x1D4ED8),
        }
    }
}
