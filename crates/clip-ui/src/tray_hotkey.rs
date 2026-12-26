use anyhow::{Result, anyhow};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemSignal {
    ToggleDrawer,
    TogglePause,
    OpenSettings,
    ClearHistory,
    Quit,
}

pub struct TrayAndHotkey {
    manager: GlobalHotKeyManager,
    active_hotkey: Option<HotKey>,
    _tray: Option<TrayIcon>,
    toggle_menu_id: MenuId,
    pause_menu_id: MenuId,
    settings_menu_id: MenuId,
    clear_menu_id: MenuId,
    quit_menu_id: MenuId,
}

impl TrayAndHotkey {
    pub fn init(hotkey_spec: &str) -> Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        let parsed = parse_hotkey_spec(hotkey_spec).unwrap_or_else(default_platform_hotkey);
        let active_hotkey = match manager.register(parsed) {
            Ok(()) => Some(parsed),
            Err(err) => {
                tracing::warn!(?err, spec = hotkey_spec, "initial global hotkey registration failed");
                None
            }
        };

        let menu = Menu::new();
        let toggle_label = format!("显示 / 隐藏 Maccy-Neo ({})", format_hotkey_label(hotkey_spec));
        let toggle_item = MenuItem::new(toggle_label, true, None);
        let pause_item = MenuItem::new("暂停 / 恢复剪贴板录制", true, None);
        let settings_item = MenuItem::new("偏好设置…", true, None);
        let clear_item = MenuItem::new("清空非置顶历史", true, None);
        let quit_item = MenuItem::new("退出 Maccy-Neo", true, None);

        let toggle_menu_id = toggle_item.id().clone();
        let pause_menu_id = pause_item.id().clone();
        let settings_menu_id = settings_item.id().clone();
        let clear_menu_id = clear_item.id().clone();
        let quit_menu_id = quit_item.id().clone();

        let _ = menu.append(&toggle_item);
        let _ = menu.append(&pause_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&settings_item);
        let _ = menu.append(&clear_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let tray = build_tray_icon().ok().and_then(|icon| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Maccy-Neo 剪贴板")
                .with_icon(icon)
                .build()
                .ok()
        });

        Ok(Self {
            manager,
            active_hotkey,
            _tray: tray,
            toggle_menu_id,
            pause_menu_id,
            settings_menu_id,
            clear_menu_id,
            quit_menu_id,
        })
    }

    pub fn update_hotkey(&mut self, hotkey_spec: &str) -> Result<()> {
        let next = parse_hotkey_spec(hotkey_spec)
            .ok_or_else(|| anyhow!("无法识别的快捷键格式：{hotkey_spec}"))?;
        if self.active_hotkey == Some(next) {
            return Ok(());
        }
        if let Some(old) = self.active_hotkey.take() {
            let _ = self.manager.unregister(old);
        }
        self.manager.register(next)?;
        self.active_hotkey = Some(next);
        Ok(())
    }

    pub fn poll_signals(&self) -> Vec<SystemSignal> {
        let mut signals = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if self.active_hotkey.is_some_and(|hk| hk.id() == ev.id)
                && ev.state == HotKeyState::Pressed
            {
                signals.push(SystemSignal::ToggleDrawer);
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.toggle_menu_id {
                signals.push(SystemSignal::ToggleDrawer);
            } else if ev.id == self.pause_menu_id {
                signals.push(SystemSignal::TogglePause);
            } else if ev.id == self.settings_menu_id {
                signals.push(SystemSignal::OpenSettings);
            } else if ev.id == self.clear_menu_id {
                signals.push(SystemSignal::ClearHistory);
            } else if ev.id == self.quit_menu_id {
                signals.push(SystemSignal::Quit);
            }
        }
        signals
    }
}

pub fn default_platform_hotkey() -> HotKey {
    #[cfg(target_os = "macos")]
    {
        HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyV)
    }
    #[cfg(not(target_os = "macos"))]
    {
        HotKey::new(Some(Modifiers::ALT), Code::KeyV)
    }
}

pub fn parse_hotkey_spec(spec: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut key_code: Option<Code> = None;

    for raw in spec.split('+') {
        let tok = raw.trim().to_ascii_lowercase();
        match tok.as_str() {
            "cmd" | "meta" | "super" | "command" => mods |= Modifiers::META,
            "ctrl" | "control" => mods |= Modifiers::CONTROL,
            "alt" | "opt" | "option" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "space" => key_code = Some(Code::Space),
            "v" => key_code = Some(Code::KeyV),
            "c" => key_code = Some(Code::KeyC),
            "h" => key_code = Some(Code::KeyH),
            "k" => key_code = Some(Code::KeyK),
            "p" => key_code = Some(Code::KeyP),
            "x" => key_code = Some(Code::KeyX),
            "b" => key_code = Some(Code::KeyB),
            "1" => key_code = Some(Code::Digit1),
            "2" => key_code = Some(Code::Digit2),
            "3" => key_code = Some(Code::Digit3),
            _ => return None,
        }
    }

    let code = key_code?;
    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    Some(HotKey::new(mods_opt, code))
}

pub fn format_hotkey_label(spec: &str) -> String {
    let mut parts = Vec::new();
    for raw in spec.split('+') {
        let tok = raw.trim().to_ascii_lowercase();
        let label = match tok.as_str() {
            "cmd" | "meta" | "super" | "command" => {
                if cfg!(target_os = "macos") { "⌘" } else { "Super+" }
            }
            "ctrl" | "control" => {
                if cfg!(target_os = "macos") { "⌃" } else { "Ctrl+" }
            }
            "alt" | "opt" | "option" => {
                if cfg!(target_os = "macos") { "⌥" } else { "Alt+" }
            }
            "shift" => {
                if cfg!(target_os = "macos") { "⇧" } else { "Shift+" }
            }
            "space" => "Space",
            other => {
                parts.push(other.to_ascii_uppercase());
                continue;
            }
        };
        parts.push(label.to_string());
    }
    parts.concat()
}

/// Generates a crisp 32x32 RGBA clipboard icon programmatically (zero external image asset).
fn build_tray_icon() -> Result<Icon> {
    const W: u32 = 32;
    const H: u32 = 32;
    let mut rgba = vec![0u8; (W * H * 4) as usize];

    for y in 0..H {
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            let in_board = (5..=26).contains(&x) && (6..=28).contains(&y);
            let is_border = in_board && (x <= 7 || x >= 24 || y <= 8 || y >= 26);
            let in_clip = (11..=20).contains(&x) && (3..=8).contains(&y);
            let in_lines = (10..=21).contains(&x) && (y == 14 || y == 18 || y == 22);

            if is_border || in_clip || in_lines {
                rgba[idx] = 245;
                rgba[idx + 1] = 248;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else if in_board {
                rgba[idx] = 59;
                rgba[idx + 1] = 130;
                rgba[idx + 2] = 246;
                rgba[idx + 3] = 210;
            }
        }
    }

    Ok(Icon::from_rgba(rgba, W, H)?)
}
