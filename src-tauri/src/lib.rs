use async_openai::{
    config::OpenAIConfig,
    types::chat::{
        ChatCompletionRequestMessage, ChatCompletionRequestSystemMessageArgs,
        ChatCompletionRequestUserMessageArgs, CreateChatCompletionRequestArgs,
    },
    Client,
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::Duration,
};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    utils::config::Color,
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, Window,
    WindowEvent,
};

#[cfg(windows)]
use windows::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
    System::Threading::CreateMutexW,
};

#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};

#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
};

#[cfg(windows)]
mod windows_selection;

const PANEL_ASPECT_RATIO: f64 = 330.0 / 500.0;
const PANEL_HIDE_ANIMATION_MS: u64 = 180;
const SNAP_ANIMATION_MS: u64 = 150;
const SNAP_ANIMATION_FRAMES: i32 = 10;
const SINGLE_INSTANCE_MUTEX_NAME: &str = "Local\\ClipQuery.SingleInstance";

#[cfg(windows)]
struct SingleInstanceGuard(HANDLE);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SelectionPayload {
    text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AssistantPayload {
    action: String,
    text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AssistantDeltaPayload {
    text: String,
    delta: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AssistantResultPayload {
    action: String,
    text: String,
    answer: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AssistantErrorPayload {
    action: String,
    text: String,
    message: String,
}

#[derive(Default)]
struct AppState {
    panel_initialized: AtomicBool,
    panel_ready: AtomicBool,
    pinned: AtomicBool,
    snap_animating: AtomicBool,
    snap_generation: AtomicU64,
    pending_selection: std::sync::Mutex<Option<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Settings {
    endpoint: String,
    api_key: String,
    model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            endpoint: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
        }
    }
}

#[tauri::command]
fn load_settings(app: AppHandle) -> Result<Settings, String> {
    read_settings(&app)
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    let normalized = Settings {
        endpoint: settings.endpoint.trim().to_string(),
        api_key: settings.api_key.trim().to_string(),
        model: settings.model.trim().to_string(),
    };

    if normalized.endpoint.is_empty() {
        return Err("URL 不能为空。".to_string());
    }
    if normalized.model.is_empty() {
        return Err("模型名称不能为空。".to_string());
    }

    let path = settings_path(&app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }

    let content = serde_json::to_string_pretty(&normalized).map_err(|err| err.to_string())?;
    fs::write(path, content).map_err(|err| err.to_string())?;
    Ok(normalized)
}

#[tauri::command]
fn panel_ready(app: AppHandle) {
    let state = app.state::<AppState>();
    state.panel_ready.store(true, Ordering::SeqCst);
    if let Some(text) = state.pending_selection.lock().ok().and_then(|mut pending| pending.take()) {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.emit("selection-to-input", SelectionPayload { text });
        }
    }
}

#[tauri::command]
fn get_panel_pinned(app: AppHandle) -> bool {
    app.state::<AppState>().pinned.load(Ordering::SeqCst)
}

#[tauri::command]
fn toggle_panel_pinned(app: AppHandle) -> bool {
    let state = app.state::<AppState>();
    let next = !state.pinned.load(Ordering::SeqCst);
    state.pinned.store(next, Ordering::SeqCst);

    if let Some(panel) = app.get_webview_window("panel") {
        if next {
            let _ = panel.show();
            set_panel_topmost(&panel);
        } else {
            clear_panel_topmost(&panel);
        }
    }

    next
}

#[tauri::command]
async fn send_message(app: AppHandle, text: String) -> Result<(), String> {
    let message = text.trim().to_string();
    if message.is_empty() {
        return Err("请输入要发送的内容。".to_string());
    }

    show_panel_focused(&app);
    app.emit(
        "assistant-loading",
        AssistantPayload {
            action: "chat".to_string(),
            text: message.clone(),
        },
    )
    .ok();

    tauri::async_runtime::spawn(async move {
        let settings = read_settings(&app).unwrap_or_default();
        match complete_stream(app.clone(), settings, message.clone()).await {
            Ok(answer) => app
                .emit(
                    "assistant-result",
                    AssistantResultPayload {
                        action: "chat".to_string(),
                        text: message,
                        answer,
                    },
                )
                .ok(),
            Err(message_error) => {
                app.emit(
                    "assistant-error",
                    AssistantErrorPayload {
                        action: "chat".to_string(),
                        text: message,
                        message: message_error,
                    },
                )
                .ok()
            }
        }
    });

    Ok(())
}

#[tauri::command]
fn hide_panel(app: AppHandle) {
    hide_panel_animated(&app);
}

#[tauri::command]
fn minimize_panel(app: AppHandle) {
    if let Some(window) = app.get_webview_window("panel") {
        let _ = window.minimize();
    }
}

#[tauri::command]
fn toggle_panel_maximize(app: AppHandle) {
    if let Some(window) = app.get_webview_window("panel") {
        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        } else {
            let _ = window.maximize();
        }
    }
}

pub fn run() {
    let _single_instance_guard = match acquire_single_instance() {
        Some(guard) => guard,
        None => return,
    };

    tauri::Builder::default()
        .manage(AppState::default())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_http::init())
        .setup(|app| {
            setup_transparent_backgrounds(app);
            setup_tray(app)?;
            start_selection_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "panel" {
                if let WindowEvent::Moved(_) = event {
                    let state = window.state::<AppState>();
                    if !state.snap_animating.load(Ordering::SeqCst) {
                        schedule_snap(window.clone());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            load_settings,
            save_settings,
            panel_ready,
            get_panel_pinned,
            toggle_panel_pinned,
            send_message,
            hide_panel,
            minimize_panel,
            toggle_panel_maximize
        ])
        .run(tauri::generate_context!())
        .expect("error while running ClipQuery");
}

#[cfg(windows)]
fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let mut name: Vec<u16> = SINGLE_INSTANCE_MUTEX_NAME.encode_utf16().collect();
    name.push(0);

    unsafe {
        let Ok(handle) = CreateMutexW(None, true, windows::core::PCWSTR(name.as_ptr())) else {
            return None;
        };
        if handle.is_invalid() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

#[cfg(not(windows))]
fn acquire_single_instance() -> Option<()> {
    Some(())
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|err| err.to_string())?
        .join("settings.json"))
}

fn read_settings(app: &AppHandle) -> Result<Settings, String> {
    let path = settings_path(app)?;
    if !path.exists() {
        return Ok(Settings::default());
    }

    let content = fs::read_to_string(path).map_err(|err| err.to_string())?;
    let mut settings: Settings = serde_json::from_str(&content).map_err(|err| err.to_string())?;
    if settings.endpoint.trim().is_empty() {
        settings.endpoint = Settings::default().endpoint;
    }
    if settings.model.trim().is_empty() {
        settings.model = Settings::default().model;
    }
    Ok(settings)
}

fn setup_transparent_backgrounds(app: &mut tauri::App) {
    let transparent = Some(Color(0, 0, 0, 0));
    for label in ["panel"] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.set_background_color(transparent);
        }
    }
}

fn setup_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "显示面板", true, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
    let hide_item = MenuItem::with_id(app, "hide", "隐藏", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &settings_item, &hide_item, &quit_item])?;

    let mut tray_builder = TrayIconBuilder::with_id("main")
        .tooltip("ClipQuery")
        .menu(&menu);
    let tray_icon_path = app.path().resolve(
        "icons/tray-32.png",
        tauri::path::BaseDirectory::Resource,
    );
    if let Ok(path) = tray_icon_path {
        if let Ok(icon) = Image::from_path(path) {
            tray_builder = tray_builder.icon(icon);
        }
    }

    tray_builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_panel_focused(app),
            "settings" => show_settings(app),
            "hide" => hide_panel_animated(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_panel_focused(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}

fn show_settings(app: &AppHandle) {
    show_panel_focused(app);
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.emit("open-settings", ());
    }
}

fn start_selection_watcher(app: AppHandle) {
    #[cfg(windows)]
    windows_selection::start(app, |app, text, _x, _y| {
        show_panel_without_focus(app);
        let state = app.state::<AppState>();
        if state.panel_ready.load(Ordering::SeqCst) {
            if let Some(panel) = app.get_webview_window("panel") {
                panel
                    .emit("selection-to-input", SelectionPayload { text: text.clone() })
                    .ok();
            }
        } else if let Ok(mut pending) = state.pending_selection.lock() {
            *pending = Some(text);
        }
    });
}

fn show_panel_focused(app: &AppHandle) {
    show_panel(app, true);
}

fn show_panel_without_focus(app: &AppHandle) {
    show_panel(app, false);
}

fn show_panel(app: &AppHandle, focus: bool) {
    if let Some(panel) = app.get_webview_window("panel") {
        let should_initialize = app
            .state::<AppState>()
            .panel_initialized
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();

        if should_initialize {
            set_panel_size_for_monitor(&panel);
        }
        if focus {
            if app.state::<AppState>().pinned.load(Ordering::SeqCst) {
                set_panel_topmost(&panel);
            } else {
                let _ = panel.set_always_on_top(true);
            }
            let _ = panel.show();
            let _ = panel.set_focus();
        } else {
            show_panel_no_activate(&panel);
        }
        ensure_panel_pinned_topmost(&panel);

        let _ = panel.emit("panel-open", ());
        let panel_clone = panel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(450));
            clear_panel_topmost(&panel_clone);
        });
    }
}

#[cfg(windows)]
fn show_panel_no_activate(panel: &tauri::WebviewWindow) {
    if let Ok(hwnd) = panel.hwnd() {
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    } else {
        let _ = panel.show();
    }
}

#[cfg(not(windows))]
fn show_panel_no_activate(panel: &tauri::WebviewWindow) {
    let _ = panel.show();
}

fn ensure_panel_pinned_topmost(panel: &tauri::WebviewWindow) {
    if panel.state::<AppState>().pinned.load(Ordering::SeqCst) {
        set_panel_topmost(panel);
    }
}

#[cfg(windows)]
fn set_panel_topmost(panel: &tauri::WebviewWindow) {
    if let Ok(hwnd) = panel.hwnd() {
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    } else {
        let _ = panel.set_always_on_top(true);
    }
}

#[cfg(not(windows))]
fn set_panel_topmost(panel: &tauri::WebviewWindow) {
    let _ = panel.set_always_on_top(true);
}

#[cfg(windows)]
fn clear_panel_topmost(panel: &tauri::WebviewWindow) {
    if panel.state::<AppState>().pinned.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(hwnd) = panel.hwnd() {
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
    } else {
        let _ = panel.set_always_on_top(false);
    }
}

#[cfg(not(windows))]
fn clear_panel_topmost(panel: &tauri::WebviewWindow) {
    if panel.state::<AppState>().pinned.load(Ordering::SeqCst) {
        return;
    }
    let _ = panel.set_always_on_top(false);
}

fn set_panel_size_for_monitor(panel: &tauri::WebviewWindow) {
    if let Some(monitor) = panel.current_monitor().ok().flatten() {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let logical_width = size.width as f64 / scale;
        let logical_height = size.height as f64 / scale;

        // Keep the physical-size compensation here for comparison, but do not use it for now.
        // let target_physical_width = 330.0;
        // let target_physical_height = 500.0;
        // let mut width = target_physical_width / scale;
        // let mut height = target_physical_height / scale;
        let mut width = 330.0;
        let mut height = 500.0;

        let max_width = (logical_width - 36.0).max(360.0);
        let max_height = (logical_height - 28.0).max(520.0);
        if width > max_width {
            width = max_width;
            height = width / PANEL_ASPECT_RATIO;
        }
        if height > max_height {
            height = max_height;
            width = height * PANEL_ASPECT_RATIO;
        }

        let x = (logical_width - width - 68.0).max(10.0);
        let y = (((logical_height - height) / 2.0) - 200.0).max(14.0);
        let _ = panel.set_size(LogicalSize::new(width.round(), height.round()));
        let _ = panel.set_position(LogicalPosition::new(x.round(), y.round()));
    }
}

fn hide_panel_animated(app: &AppHandle) {
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.emit("panel-closing", ());
        let panel_clone = panel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(PANEL_HIDE_ANIMATION_MS));
            let _ = panel_clone.hide();
        });
    }
}

fn schedule_snap(window: Window) {
    let state = window.state::<AppState>();
    let generation = state.snap_generation.fetch_add(1, Ordering::SeqCst) + 1;

    let app = window.app_handle().clone();
    thread::spawn(move || {
        wait_for_drag_release();
        thread::sleep(Duration::from_millis(120));
        let state = app.state::<AppState>();
        if state.snap_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        snap_to_edges(&window, generation);
    });
}

#[cfg(windows)]
fn is_left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn is_left_button_down() -> bool {
    false
}

#[cfg(windows)]
fn wait_for_drag_release() {
    for _ in 0..120 {
        if !is_left_button_down() {
            return;
        }
        thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(not(windows))]
fn wait_for_drag_release() {
    thread::sleep(Duration::from_millis(180));
}

fn snap_to_edges(window: &Window, generation: u64) {
    let Ok(position) = window.outer_position() else {
        return;
    };
    let Ok(size) = window.outer_size() else {
        return;
    };
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };

    let monitor_pos = monitor.position();
    let monitor_size = monitor.size();

    let left = monitor_pos.x;
    let top = monitor_pos.y;
    let right = monitor_pos.x + monitor_size.width as i32;
    let bottom = monitor_pos.y + monitor_size.height as i32;
    let width = size.width as i32;
    let height = size.height as i32;

    let mut x = position.x;
    let mut y = position.y;
    let threshold = 90;
    let margin = 15;

    if (x - left).abs() <= threshold {
        x = left + margin;
    } else if (right - (x + width)).abs() <= threshold {
        x = right - width - margin;
    }

    if (y - top).abs() <= threshold {
        y = top + margin;
    } else if (bottom - (y + height)).abs() <= threshold {
        y = bottom - height - margin;
    }

    if x != position.x || y != position.y {
        animate_window_position(window, position.x, position.y, x, y, generation);
    }
}

fn animate_window_position(
    window: &Window,
    start_x: i32,
    start_y: i32,
    target_x: i32,
    target_y: i32,
    generation: u64,
) {
    let state = window.state::<AppState>();
    state.snap_animating.store(true, Ordering::SeqCst);

    let frame_delay = Duration::from_millis((SNAP_ANIMATION_MS / SNAP_ANIMATION_FRAMES as u64).max(1));
    for frame in 1..=SNAP_ANIMATION_FRAMES {
        if state.snap_generation.load(Ordering::SeqCst) != generation || is_left_button_down() {
            state.snap_animating.store(false, Ordering::SeqCst);
            return;
        }

        let progress = frame as f64 / SNAP_ANIMATION_FRAMES as f64;
        let eased = 1.0 - (1.0 - progress).powi(3);
        let x = start_x as f64 + (target_x - start_x) as f64 * eased;
        let y = start_y as f64 + (target_y - start_y) as f64 * eased;
        let _ = window.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
        thread::sleep(frame_delay);
    }

    let _ = window.set_position(PhysicalPosition::new(target_x, target_y));
    if let Some(panel) = window.app_handle().get_webview_window("panel") {
        ensure_panel_pinned_topmost(&panel);
    }
    state.snap_animating.store(false, Ordering::SeqCst);
}

async fn complete_stream(
    app: AppHandle,
    settings: Settings,
    selected_text: String,
) -> Result<String, String> {
    if settings.api_key.trim().is_empty() {
        return Err("API Key 不能为空。".to_string());
    }

    let api_base = normalize_api_base(&settings.endpoint);
    let config = OpenAIConfig::new()
        .with_api_base(api_base)
        .with_api_key(settings.api_key);
    let client = Client::with_config(config);
    let request = CreateChatCompletionRequestArgs::default()
        .model(settings.model)
        .messages([
            ChatCompletionRequestMessage::System(
                ChatCompletionRequestSystemMessageArgs::default()
                    .content("你是 ClipQuery 桌面划词助手。请用中文直接回答用户输入，必要时解释背景、给出步骤或示例。")
                    .build()
                    .map_err(|err| err.to_string())?,
            ),
            ChatCompletionRequestMessage::User(
                ChatCompletionRequestUserMessageArgs::default()
                    .content(selected_text.clone())
                    .build()
                    .map_err(|err| err.to_string())?,
            ),
        ])
        .temperature(0.2)
        .stream(true)
        .build()
        .map_err(|err| err.to_string())?;

    let mut stream = client
        .chat()
        .create_stream(request)
        .await
        .map_err(|err| err.to_string())?;
    let mut answer = String::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| err.to_string())?;
        for choice in chunk.choices {
            if let Some(delta) = choice.delta.content {
                if delta.is_empty() {
                    continue;
                }
                answer.push_str(&delta);
                app.emit(
                    "assistant-delta",
                    AssistantDeltaPayload {
                        text: selected_text.clone(),
                        delta,
                    },
                )
                .ok();
            }
        }
    }

    if answer.trim().is_empty() {
        Err("接口响应中没有可显示的文本。".to_string())
    } else {
        Ok(answer)
    }
}

fn normalize_api_base(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    for suffix in ["/chat/completions", "/v1/chat/completions"] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            return base.trim_end_matches('/').to_string();
        }
    }
    trimmed.to_string()
}
