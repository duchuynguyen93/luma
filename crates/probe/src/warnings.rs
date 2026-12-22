//! The platform layer reports what it skipped or could not read with `log::warn!`. They are kept
//! here and written into the report before its next line. The probe runs on one thread.

use std::cell::RefCell;

thread_local! {
    static PENDING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Collect;

impl log::Log for Collect {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let text = format!("warning: {}", record.args());
            PENDING.with(|p| p.borrow_mut().push(text));
        }
    }

    fn flush(&self) {}
}

pub fn install() {
    static LOGGER: Collect = Collect;
    // Fails only when a logger is already set, and nothing else sets one.
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// The warnings logged since the last call.
pub fn take() -> Vec<String> {
    PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn warnings_are_collected_once_and_debug_lines_are_not() {
        super::install();
        log::debug!("quiet");
        log::warn!("failed (error 0x00000005)");
        assert_eq!(super::take(), ["warning: failed (error 0x00000005)"]);
        assert!(super::take().is_empty());
    }
}
