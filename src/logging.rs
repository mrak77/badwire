use std::fs::OpenOptions;
use std::sync::{Arc, Mutex};
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

pub fn init() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("badwire=info,warn"));

    let file_writer = dirs::cache_dir().and_then(|base| {
        let dir = base.join("badwire");
        std::fs::create_dir_all(&dir).ok()?;
        let log = dir.join("log");
        // Простая ротация: при превышении размера начинаем новый файл,
        // предыдущий сохраняем как log.1 (перезаписывая прежний).
        const MAX_LOG_BYTES: u64 = 1024 * 1024;
        if let Ok(meta) = std::fs::metadata(&log) {
            if meta.len() > MAX_LOG_BYTES {
                let _ = std::fs::rename(&log, dir.join("log.1"));
            }
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .ok()?;
        Some(Arc::new(Mutex::new(file)))
    });

    let stderr_layer = fmt::layer().with_writer(std::io::stderr);

    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(stderr_layer);

    if let Some(file) = file_writer {
        let file_layer = fmt::layer()
            .with_ansi(false)
            .with_writer(move || SharedFile(Arc::clone(&file)));
        registry.with(file_layer).init();
    } else {
        registry.init();
    }
}

struct SharedFile(Arc<Mutex<std::fs::File>>);

impl std::io::Write for SharedFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("log file"))?
            .write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("log file"))?
            .flush()
    }
}
