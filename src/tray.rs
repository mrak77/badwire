use ksni::blocking::TrayMethods;
use ksni::{menu, Icon, MenuItem, Tray};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub enum TrayEvent {
    ShowWindow,
    ToggleActive,
    Quit,
}

pub struct BadWireTray {
    pub active: Arc<AtomicBool>,
    pub dark_theme: Arc<AtomicBool>,
    pub tx: Sender<TrayEvent>,
    pub show_label: String,
    pub start_label: String,
    pub stop_label: String,
    pub quit_label: String,
    pub tool_tip_description: String,
}

impl Tray for BadWireTray {
    fn id(&self) -> String {
        "org.mrak77.badwire".into()
    }

    fn title(&self) -> String {
        "BadWire".into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "BadWire".into(),
            description: self.tool_tip_description.clone(),
            ..Default::default()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![build_pixmap(
            self.active.load(Ordering::Relaxed),
            self.dark_theme.load(Ordering::Relaxed),
        )]
    }

    fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
        let _ = self.tx.send(TrayEvent::ShowWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let show_tx = self.tx.clone();
        let toggle_tx = self.tx.clone();
        let quit_tx = self.tx.clone();
        let label = self.show_label.clone();
        let quit_label = self.quit_label.clone();
        let active = self.active.load(Ordering::Relaxed);
        let toggle_label = if active {
            self.stop_label.clone()
        } else {
            self.start_label.clone()
        };
        vec![
            MenuItem::Standard(menu::StandardItem {
                label,
                activate: Box::new(move |_this: &mut Self, _xdg_token: Option<String>| {
                    let _ = show_tx.send(TrayEvent::ShowWindow);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(menu::StandardItem {
                label: toggle_label,
                activate: Box::new(move |_this: &mut Self, _xdg_token: Option<String>| {
                    let _ = toggle_tx.send(TrayEvent::ToggleActive);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(menu::StandardItem {
                label: quit_label,
                activate: Box::new(move |_this: &mut Self, _xdg_token: Option<String>| {
                    let _ = quit_tx.send(TrayEvent::Quit);
                }),
                ..Default::default()
            }),
        ]
    }
}

pub fn spawn_tray(
    active: Arc<AtomicBool>,
    dark_theme: Arc<AtomicBool>,
    show_label: String,
    start_label: String,
    stop_label: String,
    quit_label: String,
) -> Option<(ksni::blocking::Handle<BadWireTray>, Receiver<TrayEvent>)> {
    let (tx, rx) = channel();
    let tray = BadWireTray {
        active,
        dark_theme,
        tx,
        show_label,
        start_label,
        stop_label,
        quit_label,
        tool_tip_description: String::new(),
    };
    match tray.spawn() {
        Ok(handle) => Some((handle, rx)),
        Err(e) => {
            tracing::warn!(error = %e, "failed to spawn tray");
            None
        }
    }
}

fn build_pixmap(active: bool, dark_theme: bool) -> Icon {
    const SIZE: usize = 22;
    let mut data = vec![0u8; SIZE * SIZE * 4];
    let (r, g, b) = if active {
        // Green matches the status-bar indicator and stays visible on both
        // light and dark panels; the old white was nearly invisible on light
        // themes.
        (0u8, 204u8, 0u8)
    } else if dark_theme {
        (200u8, 200u8, 200u8)
    } else {
        (80u8, 80u8, 80u8)
    };
    let cx = SIZE as f64 / 2.0;
    let cy = SIZE as f64 / 2.0;
    let radius = (SIZE as f64 / 2.0) - 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f64 + 0.5 - cx;
            let dy = y as f64 + 0.5 - cy;
            if dx * dx + dy * dy <= radius * radius {
                let idx = (y * SIZE + x) * 4;
                data[idx] = 255;
                data[idx + 1] = r;
                data[idx + 2] = g;
                data[idx + 3] = b;
            }
        }
    }
    Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 22;

    fn center_argb(icon: &Icon) -> [u8; 4] {
        let idx = (11 * SIZE + 11) * 4;
        [
            icon.data[idx],
            icon.data[idx + 1],
            icon.data[idx + 2],
            icon.data[idx + 3],
        ]
    }

    #[test]
    fn pixmap_size_and_transparent_background() {
        let icon = build_pixmap(true, false);
        assert_eq!(icon.width, SIZE as i32);
        assert_eq!(icon.height, SIZE as i32);
        assert_eq!(icon.data.len(), SIZE * SIZE * 4);
        assert_eq!(&icon.data[0..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn pixmap_argb_colors() {
        // Active is theme-independent green; inactive adapts to the theme.
        assert_eq!(center_argb(&build_pixmap(true, false)), [255, 0, 204, 0]);
        assert_eq!(center_argb(&build_pixmap(true, true)), [255, 0, 204, 0]);
        assert_eq!(center_argb(&build_pixmap(false, false)), [255, 80, 80, 80]);
        assert_eq!(
            center_argb(&build_pixmap(false, true)),
            [255, 200, 200, 200]
        );
    }

    fn make_tray(active: bool) -> (BadWireTray, Receiver<TrayEvent>) {
        let (tx, rx) = channel();
        let tray = BadWireTray {
            active: Arc::new(AtomicBool::new(active)),
            dark_theme: Arc::new(AtomicBool::new(false)),
            tx,
            show_label: "Show".into(),
            start_label: "Start".into(),
            stop_label: "Stop".into(),
            quit_label: "Quit".into(),
            tool_tip_description: "Simulation is off".into(),
        };
        (tray, rx)
    }

    fn item_label(item: &MenuItem<BadWireTray>) -> Option<&str> {
        match item {
            MenuItem::Standard(s) => Some(&s.label),
            _ => None,
        }
    }

    #[test]
    fn menu_structure_show_toggle_quit() {
        let (tray, _rx) = make_tray(false);
        let menu = tray.menu();
        assert_eq!(menu.len(), 5);
        assert_eq!(item_label(&menu[0]), Some("Show"));
        assert!(matches!(menu[1], MenuItem::Separator));
        assert_eq!(item_label(&menu[2]), Some("Start"));
        assert!(matches!(menu[3], MenuItem::Separator));
        assert_eq!(item_label(&menu[4]), Some("Quit"));
    }

    #[test]
    fn toggle_label_follows_active_state() {
        let (tray, _rx) = make_tray(false);
        assert_eq!(item_label(&tray.menu()[2]), Some("Start"));
        tray.active.store(true, Ordering::Relaxed);
        assert_eq!(item_label(&tray.menu()[2]), Some("Stop"));
    }

    #[test]
    fn toggle_item_sends_toggle_event() {
        let (mut tray, rx) = make_tray(false);
        let menu = tray.menu();
        if let MenuItem::Standard(item) = &menu[2] {
            (item.activate)(&mut tray, None);
        } else {
            panic!("expected standard toggle item");
        }
        assert!(matches!(rx.try_recv(), Ok(TrayEvent::ToggleActive)));
    }

    #[test]
    fn quit_item_sends_quit_event() {
        let (mut tray, rx) = make_tray(false);
        let menu = tray.menu();
        if let MenuItem::Standard(item) = &menu[4] {
            (item.activate)(&mut tray, None);
        } else {
            panic!("expected standard quit item");
        }
        assert!(matches!(rx.try_recv(), Ok(TrayEvent::Quit)));
    }

    #[test]
    fn show_item_sends_show_event() {
        let (mut tray, rx) = make_tray(false);
        let menu = tray.menu();
        if let MenuItem::Standard(item) = &menu[0] {
            (item.activate)(&mut tray, None);
        } else {
            panic!("expected standard show item");
        }
        assert!(matches!(rx.try_recv(), Ok(TrayEvent::ShowWindow)));
    }

    #[test]
    fn left_click_sends_show_event() {
        let (mut tray, rx) = make_tray(false);
        tray.activate(0, 0, None);
        assert!(matches!(rx.try_recv(), Ok(TrayEvent::ShowWindow)));
    }

    #[test]
    fn tool_tip_carries_description() {
        let (mut tray, _rx) = make_tray(false);
        let tip = tray.tool_tip();
        assert_eq!(tip.title, "BadWire");
        assert_eq!(tip.description, "Simulation is off");
        tray.tool_tip_description = "eth0: delay 100ms".into();
        assert_eq!(tray.tool_tip().description, "eth0: delay 100ms");
    }
}
