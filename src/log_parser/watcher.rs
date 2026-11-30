//! Read-only file watcher for Star Citizen `Game.log` with restart/truncation detection.

use super::{GameEvent, GameLogParser, ShipState};
use chrono::Local;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
fn file_inode(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}

#[cfg(not(unix))]
fn file_inode(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

pub struct GameLogWatcher {
    log_path: PathBuf,
    parser: Arc<Mutex<GameLogParser>>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl GameLogWatcher {
    pub fn new(log_path: PathBuf, parser: Arc<Mutex<GameLogParser>>) -> Self {
        Self {
            log_path,
            parser,
            stop_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }

    /// Reads the existing Game.log once to hydrate initial state without firing live proactive alerts.
    pub fn hydrate(&self) -> (Option<u64>, u64) {
        let Ok(meta) = std::fs::metadata(&self.log_path) else {
            return (None, 0);
        };
        let inode = file_inode(&meta);
        let Ok(file) = File::open(&self.log_path) else {
            return (Some(inode), 0);
        };
        let mut reader = BufReader::new(file);
        let mut buf = String::new();
        let mut guard = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        guard.reset_for_new_session();
        while let Ok(n) = reader.read_line(&mut buf) {
            if n == 0 {
                break;
            }
            guard.parse_line(&buf);
            buf.clear();
        }
        let offset = reader.stream_position().unwrap_or(meta.len());
        (Some(inode), offset)
    }

    pub fn start<F>(&mut self, initial_inode: Option<u64>, initial_offset: u64, on_event: F)
    where
        F: Fn(GameEvent, ShipState) + Send + 'static,
    {
        let log_path = self.log_path.clone();
        let parser = self.parser.clone();
        let stop = self.stop_flag.clone();

        self.handle = Some(thread::spawn(move || {
            let mut inode = initial_inode;
            let mut offset = initial_offset;
            while !stop.load(Ordering::Relaxed) {
                if let Ok(meta) = std::fs::metadata(&log_path) {
                    let cur_ino = file_inode(&meta);
                    let cur_size = meta.len();

                    // Detect SC restart (new file inode or truncated Game.log)
                    if inode.is_some_and(|prev| prev != cur_ino) || cur_size < offset {
                        let snapshot = {
                            let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
                            p.reset_for_new_session();
                            p.state.clone()
                        };
                        offset = 0;
                        inode = Some(cur_ino);
                        let restart_evt = GameEvent {
                            kind: "session_start".into(),
                            summary: "Neue Star-Citizen-Session erkannt (Game.log neu gestartet).".into(),
                            timestamp: Local::now().format("%H:%M:%S").to_string(),
                            proactive: false,
                            priority: 1,
                        };
                        on_event(restart_evt, snapshot);
                    }
                    if inode.is_none() {
                        inode = Some(cur_ino);
                    }

                    if cur_size > offset
                        && let Ok(mut file) = File::open(&log_path)
                        && file.seek(SeekFrom::Start(offset)).is_ok()
                    {
                        let mut reader = BufReader::new(file);
                        let mut line = String::new();
                        let mut emitted = Vec::new();
                        let snapshot = {
                            let mut p = parser.lock().unwrap_or_else(|e| e.into_inner());
                            while let Ok(n) = reader.read_line(&mut line) {
                                if n == 0 {
                                    break;
                                }
                                if let Some(ev) = p.parse_line(&line) {
                                    emitted.push(ev);
                                }
                                line.clear();
                            }
                            offset = reader.stream_position().unwrap_or(cur_size);
                            p.state.clone()
                        };
                        for ev in emitted {
                            on_event(ev, snapshot.clone());
                        }
                    }
                }
                thread::sleep(Duration::from_millis(350));
            }
        }));
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
