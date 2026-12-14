//! Directly draggable widget, anchored to its monitor's usable area.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{
    AppHandle, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

pub const LABEL: &str = "widget";
const DEFAULT_MARGIN: i32 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Background opacity, 0 (fully transparent) to 1.
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    /// Saved top-left corner in physical pixels.
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    placement: Option<Placement>,
    /// Custom background colour (`#rrggbb`); `None` follows the theme.
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub sessions: SessionsMode,
    /// Provider ids shown in the widget (usage rows and sessions).
    #[serde(default = "default_providers")]
    pub providers: Vec<String>,
}

/// How live sessions appear in the widget.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionsMode {
    /// Counts of sessions waiting, working, and done.
    #[default]
    Summary,
    /// One line per session with project, state and time.
    List,
    Hidden,
}

/// Accepts `#rrggbb` only, normalised to lowercase.
pub fn valid_color(color: &str) -> Option<String> {
    let hex = color.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

fn default_providers() -> Vec<String> {
    crate::bar::SHOWN_BY_DEFAULT.map(String::from).to_vec()
}

fn default_opacity() -> f64 {
    0.55
}

impl Default for WidgetSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            opacity: default_opacity(),
            x: None,
            y: None,
            placement: None,
            color: None,
            sessions: SessionsMode::default(),
            providers: default_providers(),
        }
    }
}

pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

pub fn open(app: &AppHandle, settings: &WidgetSettings) -> tauri::Result<()> {
    if let Some(w) = window(app) {
        return w.show();
    }
    let w = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("widget.html".into()))
        .title("AI Usage — widget")
        .inner_size(230.0, 90.0)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()?;

    let screens = screens(&w)?;
    let position = restore_position(settings, &screens, w.outer_size()?);
    *app.state::<PositionState>().0.lock().unwrap() = PositionTracker {
        screens,
        target: Some(position),
        ..PositionTracker::default()
    };
    w.set_position(position)?;
    w.show()?;
    // Must come after show(): on Linux the input shape needs a realized
    // GDK window, and tao panics if there is none yet.
    w.set_ignore_cursor_events(false)
}

pub fn close(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.destroy();
    }
}

/// Recover the widget without requiring a move/pin mode.
pub fn reset_position(app: &AppHandle) -> tauri::Result<()> {
    let Some(w) = window(app) else { return Ok(()) };
    let screens = screens(&w)?;
    let position = restore_position(&WidgetSettings::default(), &screens, w.outer_size()?);
    crate::change_settings(app, |s| {
        s.widget.x = Some(position.x);
        s.widget.y = Some(position.y);
        s.widget.placement = screens
            .first()
            .map(|screen| Placement::at(screen, position));
    })
    .map_err(std::io::Error::other)?;
    let state = app.state::<PositionState>();
    let mut tracker = state.0.lock().unwrap();
    tracker.moved = None;
    tracker.target = Some(position);
    drop(tracker);
    w.set_position(position)
}

/// The page reports its content size so the window hugs it.
pub fn fit(app: &AppHandle, width: f64, height: f64) {
    if let Some(w) = window(app) {
        let size = LogicalSize::new(width.clamp(120.0, 600.0), height.clamp(40.0, 600.0));
        let changed = {
            let state = app.state::<PositionState>();
            let mut tracker = state.0.lock().unwrap();
            if tracker.size == Some(size) {
                false
            } else {
                tracker.size = Some(size);
                true
            }
        };
        if changed {
            let _ = w.set_size(size);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Screen {
    name: Option<String>,
    origin: PhysicalPosition<i32>,
    work_origin: PhysicalPosition<i32>,
    work_size: PhysicalSize<u32>,
    scale: f64,
}

impl From<Monitor> for Screen {
    fn from(m: Monitor) -> Self {
        Self {
            name: m.name().cloned(),
            origin: *m.position(),
            work_origin: m.work_area().position,
            work_size: m.work_area().size,
            scale: m.scale_factor(),
        }
    }
}

fn screens(w: &WebviewWindow) -> tauri::Result<Vec<Screen>> {
    let mut monitors = w.available_monitors()?;
    let primary = w.primary_monitor()?;
    monitors.sort_by_key(|m| {
        (
            primary
                .as_ref()
                .is_none_or(|p| p.position() != m.position()),
            m.position().x,
            m.position().y,
        )
    });
    Ok(monitors.into_iter().map(Screen::from).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Placement {
    screen: Screen,
    // Logical offset within the monitor's work area, independent of scale.
    x: f64,
    y: f64,
}

impl Placement {
    fn at(screen: &Screen, position: PhysicalPosition<i32>) -> Self {
        Self {
            screen: screen.clone(),
            x: (f64::from(position.x) - f64::from(screen.work_origin.x)) / screen.scale,
            y: (f64::from(position.y) - f64::from(screen.work_origin.y)) / screen.scale,
        }
    }
}

fn clamp(
    position: PhysicalPosition<i32>,
    screen: &Screen,
    size: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    let right = i64::from(screen.work_origin.x)
        + i64::from(screen.work_size.width.saturating_sub(size.width));
    let bottom = i64::from(screen.work_origin.y)
        + i64::from(screen.work_size.height.saturating_sub(size.height));
    PhysicalPosition::new(
        i64::from(position.x).clamp(i64::from(screen.work_origin.x), right) as i32,
        i64::from(position.y).clamp(i64::from(screen.work_origin.y), bottom) as i32,
    )
}

fn overlap(position: PhysicalPosition<i32>, size: PhysicalSize<u32>, screen: &Screen) -> i64 {
    let left = i64::from(position.x).max(i64::from(screen.work_origin.x));
    let top = i64::from(position.y).max(i64::from(screen.work_origin.y));
    let right = (i64::from(position.x) + i64::from(size.width))
        .min(i64::from(screen.work_origin.x) + i64::from(screen.work_size.width));
    let bottom = (i64::from(position.y) + i64::from(size.height))
        .min(i64::from(screen.work_origin.y) + i64::from(screen.work_size.height));
    (right - left).max(0) * (bottom - top).max(0)
}

fn screen_at(
    screens: &[Screen],
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> Option<&Screen> {
    screens
        .iter()
        .max_by_key(|screen| overlap(position, size, screen))
        .filter(|screen| overlap(position, size, screen) > 0)
}

fn restore_position(
    settings: &WidgetSettings,
    screens: &[Screen],
    size: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    if let Some(saved) = &settings.placement {
        let screen = screens
            .iter()
            .filter(|s| s.name == saved.screen.name)
            .min_by_key(|s| {
                (i64::from(s.origin.x) - i64::from(saved.screen.origin.x)).abs()
                    + (i64::from(s.origin.y) - i64::from(saved.screen.origin.y)).abs()
            });
        if let Some(screen) = screen {
            return clamp(
                PhysicalPosition::new(
                    screen
                        .work_origin
                        .x
                        .saturating_add((saved.x * screen.scale).round() as i32),
                    screen
                        .work_origin
                        .y
                        .saturating_add((saved.y * screen.scale).round() as i32),
                ),
                screen,
                size,
            );
        }
    } else if let (Some(x), Some(y)) = (settings.x, settings.y) {
        let position = PhysicalPosition::new(x, y);
        if let Some(screen) = screen_at(screens, position, size) {
            return clamp(position, screen, size);
        }
    }
    screens
        .first()
        .map(|screen| {
            let margin = (f64::from(DEFAULT_MARGIN) * screen.scale).round() as i32;
            clamp(
                PhysicalPosition::new(
                    screen
                        .work_origin
                        .x
                        .saturating_add(screen.work_size.width as i32)
                        .saturating_sub(size.width as i32)
                        .saturating_sub(margin),
                    screen.work_origin.y.saturating_add(margin),
                ),
                screen,
                size,
            )
        })
        .unwrap_or_else(|| PhysicalPosition::new(DEFAULT_MARGIN, DEFAULT_MARGIN))
}

#[derive(Default)]
pub struct PositionState(Mutex<PositionTracker>);

#[derive(Default)]
struct PositionTracker {
    screens: Vec<Screen>,
    moved: Option<(PhysicalPosition<i32>, Instant)>,
    target: Option<PhysicalPosition<i32>>,
    size: Option<LogicalSize<f64>>,
}

pub fn moved(app: &AppHandle, position: PhysicalPosition<i32>) {
    let state = app.state::<PositionState>();
    let mut tracker = state.0.lock().unwrap();
    if tracker.target == Some(position) {
        tracker.target = None;
    } else {
        tracker.moved = Some((position, Instant::now()));
    }
}

/// Save once the drag settles, and restore the saved anchor on monitor changes.
pub fn maintain(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let Ok(screens) = screens(&w) else { return };
    if screens.is_empty() {
        return;
    }
    let Ok(size) = w.outer_size() else { return };
    let (changed, moved) = {
        let state = app.state::<PositionState>();
        let mut tracker = state.0.lock().unwrap();
        let changed = tracker.screens != screens;
        let settled = tracker
            .moved
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_millis(700));
        if changed {
            tracker.screens = screens.clone();
            tracker.moved = None;
        }
        (changed, if settled { tracker.moved.take() } else { None })
    };
    if changed {
        let settings = app
            .state::<crate::Snapshot>()
            .settings
            .lock()
            .unwrap()
            .widget
            .clone();
        let position = restore_position(&settings, &screens, size);
        app.state::<PositionState>().0.lock().unwrap().target = Some(position);
        let _ = w.set_position(position);
    } else if let Some((position, _)) = moved {
        let Some(screen) = screen_at(&screens, position, size) else {
            return;
        };
        let clamped = clamp(position, screen, size);
        if clamped != position {
            app.state::<PositionState>().0.lock().unwrap().target = Some(clamped);
            let _ = w.set_position(clamped);
        }
        let placement = Placement::at(screen, clamped);
        let _ = crate::change_settings(app, |s| {
            s.widget.x = Some(clamped.x);
            s.widget.y = Some(clamped.y);
            s.widget.placement = Some(placement);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, x: i32, y: i32, width: u32, height: u32, scale: f64) -> Screen {
        Screen {
            name: Some(name.into()),
            origin: PhysicalPosition::new(x, y),
            work_origin: PhysicalPosition::new(x, y),
            work_size: PhysicalSize::new(width, height),
            scale,
        }
    }

    #[test]
    fn restores_monitor_relative_position_after_layout_and_scale_change() {
        let saved = screen("external", 1920, -500, 3840, 2160, 2.0);
        let settings = WidgetSettings {
            placement: Some(Placement::at(&saved, PhysicalPosition::new(2120, -200))),
            ..Default::default()
        };
        let screens = [
            screen("main", 0, 0, 1920, 1080, 1.0),
            screen("external", -1920, 0, 1920, 1080, 1.0),
        ];
        assert_eq!(
            restore_position(&settings, &screens, PhysicalSize::new(230, 100)),
            PhysicalPosition::new(-1820, 150)
        );
    }

    #[test]
    fn disconnected_monitor_falls_back_without_losing_the_saved_anchor() {
        let main = screen("main", 0, 30, 1920, 1050, 1.0);
        let external = screen("external", 1920, -500, 1920, 1080, 1.0);
        let settings = WidgetSettings {
            placement: Some(Placement::at(&external, PhysicalPosition::new(2120, -200))),
            ..Default::default()
        };
        let size = PhysicalSize::new(230, 100);
        assert_eq!(
            overlap(
                restore_position(&settings, std::slice::from_ref(&main), size),
                size,
                &main
            ),
            23000
        );
        assert_eq!(
            restore_position(&settings, &[main, external], size),
            PhysicalPosition::new(2120, -200)
        );
    }

    #[test]
    fn legacy_negative_coordinates_are_preserved_and_invalid_ones_recovered() {
        let screens = [
            screen("main", 0, 30, 1920, 1050, 1.0),
            screen("left", -1920, -400, 1920, 1080, 1.0),
        ];
        let mut settings = WidgetSettings {
            x: Some(-500),
            y: Some(-250),
            ..Default::default()
        };
        let size = PhysicalSize::new(230, 100);
        assert_eq!(
            restore_position(&settings, &screens, size),
            PhysicalPosition::new(-500, -250)
        );
        settings.x = Some(6395);
        settings.y = Some(-593);
        assert_eq!(
            overlap(
                restore_position(&settings, &screens, size),
                size,
                &screens[0]
            ),
            23000
        );
    }

    #[test]
    fn duplicate_names_choose_nearest_original_monitor() {
        let screens = [
            screen("same", 0, 0, 1920, 1080, 1.0),
            screen("same", 1920, 0, 1920, 1080, 1.0),
        ];
        let settings = WidgetSettings {
            placement: Some(Placement::at(&screens[1], PhysicalPosition::new(2200, 100))),
            ..Default::default()
        };
        assert_eq!(
            restore_position(&settings, &screens, PhysicalSize::new(230, 100)),
            PhysicalPosition::new(2200, 100)
        );
    }

    #[test]
    fn validates_hex_colors() {
        assert_eq!(valid_color("#1A2B3C").as_deref(), Some("#1a2b3c"));
        assert_eq!(valid_color("1a2b3c"), None);
        assert_eq!(valid_color("#12345"), None);
        assert_eq!(valid_color("#12345g"), None);
    }
}
