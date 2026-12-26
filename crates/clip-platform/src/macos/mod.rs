pub mod app_icon;
pub mod clipboard;
pub mod launch_agent;
pub mod ocr;
pub mod paste;
pub mod window;

pub use app_icon::extract_app_icon_and_color;
pub use clipboard::{
    MacClipboardWatcher, frontmost_app_info, stop_main_run_loop, write_concealed_marker_item,
};
pub use launch_agent::set_launch_at_login;
pub use ocr::{recognize_image_bytes, recognize_image_text};
pub use paste::MacAutoPaster;
pub use window::{
    activate_app_deferred, configure_overlay_window, cursor_screen_centered_bounds_gpui,
    cursor_screen_drawer_bounds_gpui, hide_app_deferred, hide_window_raw,
    reposition_window_to_cursor_screen, should_preserve_overlay_on_deactivate,
};

/// Reads live resident memory size via Mach `task_info(MACH_TASK_BASIC_INFO)`.
pub fn current_rss_kb() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct TimeValueT {
        seconds: i32,
        microseconds: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: TimeValueT,
        system_time: TimeValueT,
        policy: i32,
        suspend_count: i32,
    }

    const MACH_TASK_BASIC_INFO: u32 = 20;
    const KERN_SUCCESS: i32 = 0;

    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(
            target_task: u32,
            flavor: u32,
            task_info_out: *mut MachTaskBasicInfo,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let mut info = MachTaskBasicInfo::default();
    let mut count = (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;
    let kr = unsafe { task_info(mach_task_self(), MACH_TASK_BASIC_INFO, &mut info, &mut count) };
    if kr == KERN_SUCCESS {
        info.resident_size / 1024
    } else {
        0
    }
}
