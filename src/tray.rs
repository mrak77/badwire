use ksni::blocking::TrayMethods;
use ksni::{menu, Icon, MenuItem, Tray};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub enum TrayEvent {
    ShowWindow,
}

pub struct BadWireTray {
    pub active: Arc<AtomicBool>,
    pub dark_theme: Arc<AtomicBool>,
    pub tx: Sender<TrayEvent>,
    pub show_label: String,
}

impl Tray for BadWireTray {
    fn id(&self) -> String {
        "org.mrak77.badwire".into()
    }

    fn title(&self) -> String {
        "BadWire".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![build_pixmap(
            self.active.load(Ordering::Relaxed),
            self.dark_theme.load(Ordering::Relaxed),
        )]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayEvent::ShowWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let tx = self.tx.clone();
        let label = self.show_label.clone();
        vec![MenuItem::Standard(menu::StandardItem {
            label,
            activate: Box::new(move |_this: &mut Self| {
                let _ = tx.send(TrayEvent::ShowWindow);
            }),
            ..Default::default()
        })]
    }
}

pub fn spawn_tray(
    active: Arc<AtomicBool>,
    dark_theme: Arc<AtomicBool>,
    show_label: String,
) -> Option<(ksni::blocking::Handle<BadWireTray>, Receiver<TrayEvent>)> {
    let (tx, rx) = channel();
    let tray = BadWireTray {
        active,
        dark_theme,
        tx,
        show_label,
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
        (255u8, 255u8, 255u8)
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
        assert_eq!(
            center_argb(&build_pixmap(true, false)),
            [255, 255, 255, 255]
        );
        assert_eq!(center_argb(&build_pixmap(false, false)), [255, 80, 80, 80]);
        assert_eq!(
            center_argb(&build_pixmap(false, true)),
            [255, 200, 200, 200]
        );
    }
}
