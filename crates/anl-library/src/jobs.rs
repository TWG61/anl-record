//! Long work on video files (copies, edits, repairs): how far it is, stopping it, and which
//! files it holds, so a video can be deleted while the app itself is still busy with it.

use anl_core::{Error, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobKind {
    Share,
    Small,
    Edit,
    Repair,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobInfo {
    pub id: u64,
    pub kind: JobKind,
    /// The video the work is about.
    pub path: String,
    /// 0 to 1.
    pub progress: f64,
}

/// One running piece of work.
pub struct Job {
    id: u64,
    kind: JobKind,
    files: Vec<PathBuf>,
    stop: AtomicBool,
    permille: AtomicU32,
}

impl Job {
    /// Work nobody can see or stop (tests, tiny jobs).
    pub fn hidden() -> Self {
        Self { id: 0, kind: JobKind::Edit, files: Vec::new(), stop: AtomicBool::new(false), permille: AtomicU32::new(0) }
    }

    pub fn set_progress(&self, done: f64) {
        self.permille.store((done.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// `Err` once the user stopped the work.
    pub fn go_on(&self) -> Result<()> {
        if self.stopped() { Err(Error::msg("stopped")) } else { Ok(()) }
    }
}

#[derive(Default)]
pub struct Jobs {
    running: Mutex<Vec<Arc<Job>>>,
    next: AtomicU64,
}

/// Keeps the job in the list until the work ends, however it ends.
pub struct Running<'a> {
    jobs: &'a Jobs,
    job: Arc<Job>,
}

impl std::ops::Deref for Running<'_> {
    type Target = Job;
    fn deref(&self) -> &Job {
        &self.job
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.jobs.running.lock().unwrap().retain(|j| j.id != self.job.id);
    }
}

impl Jobs {
    /// `files`: everything the work reads or writes, the video it is about first.
    pub fn start(&self, kind: JobKind, files: Vec<PathBuf>) -> Running<'_> {
        let job = Arc::new(Job { id: self.next.fetch_add(1, Ordering::Relaxed) + 1, kind, files, ..Job::hidden() });
        self.running.lock().unwrap().push(job.clone());
        Running { jobs: self, job }
    }

    pub fn list(&self) -> Vec<JobInfo> {
        let running = self.running.lock().unwrap();
        running
            .iter()
            .map(|j| JobInfo {
                id: j.id,
                kind: j.kind,
                path: j.files.first().map(|p| crate::plain(p)).unwrap_or_default(),
                progress: j.permille.load(Ordering::Relaxed) as f64 / 1000.0,
            })
            .collect()
    }

    pub fn busy(&self) -> bool {
        !self.running.lock().unwrap().is_empty()
    }

    /// Before the app ends: stops everything and waits for it, so no half-made file stays behind.
    pub fn stop_all(&self, patience: Duration) {
        let end = Instant::now() + patience;
        while self.busy() && Instant::now() < end {
            self.running.lock().unwrap().iter().for_each(|j| j.stop());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn stop(&self, id: u64) {
        if let Some(j) = self.running.lock().unwrap().iter().find(|j| j.id == id) {
            j.stop();
        }
    }

    /// Stops all work on `file` and waits until the file is let go.
    pub fn stop_using(&self, file: &Path, patience: Duration) {
        let end = Instant::now() + patience;
        loop {
            let mut busy = false;
            for j in self.running.lock().unwrap().iter().filter(|j| j.files.iter().any(|f| same_file(f, file))) {
                j.stop();
                busy = true;
            }
            if !busy || Instant::now() >= end {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    crate::plain(a) == crate::plain(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_stops_the_work_on_that_file_only() {
        let jobs = Jobs::default();
        std::thread::scope(|s| {
            let other = jobs.start(JobKind::Share, vec!["b.mp4".into()]);
            let (tx, rx) = std::sync::mpsc::channel();
            let jobs = &jobs;
            let worker = s.spawn(move || {
                let job = jobs.start(JobKind::Small, vec!["a.mp4".into(), "a_small.mp4.part".into()]);
                tx.send(()).unwrap();
                while job.go_on().is_ok() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            rx.recv().unwrap();
            assert_eq!(jobs.list().len(), 2);
            jobs.stop_using(Path::new("a.mp4"), Duration::from_secs(5));
            assert_eq!(jobs.list().len(), 1, "the work on a.mp4 ended before stop_using returned");
            assert!(!other.stopped());
            worker.join().unwrap();
        });
        assert!(jobs.list().is_empty());
    }

    #[test]
    fn long_and_plain_paths_are_the_same_file() {
        assert!(same_file(Path::new(r"\\?\C:\v\a.mp4"), Path::new(r"C:\v\a.mp4")));
        assert!(!same_file(Path::new(r"C:\v\a.mp4"), Path::new(r"C:\v\b.mp4")));
    }
}
