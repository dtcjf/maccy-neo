use anyhow::Result;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub enum SystemSignal {
    ToggleDrawer,
    Quit,
}

pub struct TrayAndHotkey {
    _manager: GlobalHotKeyManager,
    hotkey_id: u32,
    _tray: Option<TrayIcon>,
    toggle_menu_id: MenuId,
    quit_menu_id: MenuId,
}

impl TrayAndHotkey {
    pub fn init() -> Result<Self> {
        let manager = GlobalHotKeyManager::new()?;

        #[cfg(target_os = "macos")]
        let hotkey = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyV);
        #[cfg(not(target_os = "macos"))]
        let hotkey = HotKey::new(Some(Modifiers::ALT), Code::KeyV);

        manager.register(hotkey)?;

        let menu = Menu::new();
        let toggle_item = MenuItem::new("显示 / 隐藏 Maccy-Neo (⌘⇧V)", true, None);
        let quit_item = MenuItem::new("退出 Maccy-Neo", true, None);
        let toggle_menu_id = toggle_item.id().clone();
        let quit_menu_id = quit_item.id().clone();
        let _ = menu.append(&toggle_item);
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
            _manager: manager,
            hotkey_id: hotkey.id(),
            _tray: tray,
            toggle_menu_id,
            quit_menu_id,
        })
    }

    pub fn poll_signals(&self) -> Vec<SystemSignal> {
        let mut signals = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.id == self.hotkey_id && ev.state == HotKeyState::Pressed {
                signals.push(SystemSignal::ToggleDrawer);
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.toggle_menu_id {
                signals.push(SystemSignal::ToggleDrawer);
            } else if ev.id == self.quit_menu_id {
                signals.push(SystemSignal::Quit);
            }
        }
        signals
    }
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
            let is_border = in_board
                && (x <= 7 || x >= 24 || y <= 8 || y >= 26);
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
