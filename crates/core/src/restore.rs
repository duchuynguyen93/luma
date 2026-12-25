//! "HDR before the preset", kept on disk. Windows stores the HDR switch across reboots, so a
//! crash while a preset holds HDR would otherwise leave it switched for good. Refresh rate and
//! levels are not stored.
//!
//! What the caller of [`Engine`](crate::engine::Engine) has to do:
//! 1. at start-up, [`HdrStateFile::load`] and pass the result to `Engine::with_hdr_restore`:
//!    the first ticks switch HDR back (or keep the value, if the preset's game still runs);
//! 2. after **every** `tick` and **before** running its actions,
//!    [`HdrStateFile::sync`] with `engine.restore_points().hdr`. The file is then written before
//!    a preset switches HDR, and removed once the monitor shows the old value again.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::model::MonitorKey;
use crate::store::{StoreError, write_atomic};

/// HDR state to go back to, per monitor.
pub type HdrPoints = BTreeMap<MonitorKey, bool>;

/// What bringing the file up to date takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskOp {
    Keep,
    Write,
    Remove,
}

/// `on_disk` is `None` when the content of the file is not known.
pub fn disk_op(on_disk: Option<&HdrPoints>, now: &HdrPoints) -> DiskOp {
    if on_disk == Some(now) {
        DiskOp::Keep
    } else if now.is_empty() {
        DiskOp::Remove
    } else {
        DiskOp::Write
    }
}

#[derive(Clone, Debug)]
pub struct HdrStateFile {
    path: PathBuf,
    on_disk: Option<HdrPoints>,
}

impl HdrStateFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            on_disk: None,
        }
    }

    /// Missing file => nothing to restore. An invalid file is moved to `<name>.bad` and reported;
    /// the caller logs it and goes on with no restore points.
    pub fn load(&mut self) -> Result<HdrPoints, StoreError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.on_disk = Some(HdrPoints::new());
                return Ok(HdrPoints::new());
            }
            Err(source) => return Err(self.io(source)),
        };
        match serde_json::from_slice::<HdrPoints>(&bytes) {
            Ok(points) => {
                self.on_disk = Some(points.clone());
                Ok(points)
            }
            Err(source) => {
                let mut bad = self.path.as_os_str().to_owned();
                bad.push(".bad");
                let bad = PathBuf::from(bad);
                let backup = std::fs::rename(&self.path, &bad).ok().map(|()| bad);
                Err(StoreError::Corrupt {
                    path: self.path.clone(),
                    source,
                    backup,
                })
            }
        }
    }

    /// Makes the file say `now`: written atomically, removed when there is nothing to restore.
    /// A failure is retried by the next call.
    pub fn sync(&mut self, now: &HdrPoints) -> Result<(), StoreError> {
        match disk_op(self.on_disk.as_ref(), now) {
            DiskOp::Keep => return Ok(()),
            DiskOp::Write => {
                let bytes = serde_json::to_vec_pretty(now).map_err(|e| self.io(e.into()))?;
                write_atomic(&self.path, &bytes).map_err(|e| self.io(e))?;
            }
            DiskOp::Remove => match std::fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(self.io(e)),
            },
        }
        self.on_disk = Some(now.clone());
        Ok(())
    }

    fn io(&self, source: std::io::Error) -> StoreError {
        StoreError::Io {
            path: self.path.clone(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Action, Engine, apply};
    use crate::mock::{MockDisplays, TUF};
    use crate::model::{AppKey, Config, Look, Monitor, Preset};
    use crate::schedule::Now;

    const NOW: Now = Now {
        unix: 1_800_000_000,
        utc_offset_min: 7 * 60,
    };

    fn tuf() -> MonitorKey {
        MonitorKey::new(TUF)
    }

    fn hdr_preset() -> Config {
        let mut look = Look::default();
        look.hdr.insert(tuf(), true);
        Config {
            presets: vec![Preset {
                id: "g".into(),
                name: "g".into(),
                app: AppKey::new("game.exe"),
                look,
                enabled: true,
            }],
            ..Config::default()
        }
    }

    /// One tick in the documented order: tick, sync, run the actions.
    fn step(
        engine: &mut Engine,
        file: &mut HdrStateFile,
        running: &[AppKey],
        monitors: &mut [Monitor],
    ) -> Vec<Action> {
        let actions = engine.tick(&hdr_preset(), NOW, running, &mut None, monitors);
        file.sync(&engine.restore_points().hdr).unwrap();
        for a in &actions {
            apply(monitors, a);
        }
        actions
    }

    /// Starts a preset, then "crashes": only the file and the monitors survive.
    fn crash_during_preset(path: &std::path::Path) -> Vec<Monitor> {
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let running = [AppKey::new("game.exe")];
        step(
            &mut Engine::new(),
            &mut HdrStateFile::new(path),
            &running,
            &mut monitors,
        );
        assert_eq!(monitors[0].hdr, Some(true));
        assert!(path.exists());
        monitors
    }

    fn restart(path: &std::path::Path) -> (Engine, HdrStateFile) {
        let mut file = HdrStateFile::new(path);
        let engine = Engine::with_hdr_restore(file.load().unwrap());
        (engine, file)
    }

    #[test]
    fn disk_op_writes_removes_or_keeps() {
        let none = HdrPoints::new();
        let off = HdrPoints::from([(tuf(), false)]);
        let on = HdrPoints::from([(tuf(), true)]);
        assert_eq!(disk_op(None, &none), DiskOp::Remove);
        assert_eq!(disk_op(None, &off), DiskOp::Write);
        assert_eq!(disk_op(Some(&none), &none), DiskOp::Keep);
        assert_eq!(disk_op(Some(&off), &off), DiskOp::Keep);
        assert_eq!(disk_op(Some(&off), &on), DiskOp::Write);
        assert_eq!(disk_op(Some(&off), &none), DiskOp::Remove);
    }

    #[test]
    fn hdr_is_restored_after_a_crash_and_the_file_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdr-restore.json");
        let mut monitors = crash_during_preset(&path);
        let (mut engine, mut file) = restart(&path);
        let actions = step(&mut engine, &mut file, &[], &mut monitors);
        assert_eq!(
            actions,
            vec![Action::SetHdr {
                monitor: tuf(),
                on: false
            }]
        );
        assert!(path.exists(), "kept until the monitor shows the old value");
        step(&mut engine, &mut file, &[], &mut monitors);
        assert_eq!(monitors[0].hdr, Some(false));
        assert!(!path.exists());
    }

    #[test]
    fn a_game_still_running_after_the_crash_keeps_the_original_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdr-restore.json");
        let mut monitors = crash_during_preset(&path);
        let (mut engine, mut file) = restart(&path);
        let running = [AppKey::new("game.exe")];
        assert!(step(&mut engine, &mut file, &running, &mut monitors).is_empty());
        assert_eq!(engine.restore_points().hdr.get(&tuf()), Some(&false));
        step(&mut engine, &mut file, &[], &mut monitors);
        step(&mut engine, &mut file, &[], &mut monitors);
        assert_eq!(monitors[0].hdr, Some(false));
        assert!(!path.exists());
    }

    #[test]
    fn a_missing_file_is_empty_and_a_corrupt_one_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdr-restore.json");
        let mut file = HdrStateFile::new(&path);
        assert!(file.load().unwrap().is_empty());
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(matches!(file.load(), Err(StoreError::Corrupt { .. })));
        assert!(!path.exists());
        assert!(dir.path().join("hdr-restore.json.bad").exists());
        assert!(file.load().unwrap().is_empty());
    }
}
