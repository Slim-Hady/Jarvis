//! Non-blocking Background Job Coordinator, Live Step Timeline, and Safety Gate Approval
//! channel (`ADR-AA-02`, `ADR-AA-04`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

pub const JOB_UPDATED_EVENT: &str = "job:updated";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    WaitingApproval,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobStep {
    pub index: usize,
    pub label: String,
    /// `"running"`, `"done"`, `"error"`, `"denied"`, or `"waiting_approval"`.
    pub status: String,
    pub detail: String,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingApproval {
    pub job_id: String,
    pub step_index: usize,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobSnapshot {
    pub id: String,
    pub goal: String,
    pub status: JobStatus,
    pub steps: Vec<JobStep>,
    pub pending_approval: Option<PendingApproval>,
    pub final_reply: Option<String>,
    pub error: Option<String>,
    pub started_at_ms: u64,
    pub elapsed_ms: u64,
}

struct ActiveJobInner {
    snapshot: JobSnapshot,
    started_instant: Instant,
    step_started: Option<Instant>,
    cancel_flag: Arc<AtomicBool>,
    approval_tx: Option<oneshot::Sender<bool>>,
}

/// Shared coordinator managing the active autonomous task, live step updates,
/// Review-mode approval prompts, and instant Stop cancellation.
#[derive(Clone, Default)]
pub struct JobManager {
    inner: Arc<Mutex<Option<ActiveJobInner>>>,
    counter: Arc<AtomicU64>,
}

impl JobManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a new tracked job, cancelling any previous running job cleanly.
    pub fn start_job(&self, goal: &str) -> (String, Arc<AtomicBool>, JobSnapshot) {
        let seq = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("job_{seq}");
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let now_ms = unix_now_ms();

        let snap = JobSnapshot {
            id: id.clone(),
            goal: goal.trim().to_string(),
            status: JobStatus::Running,
            steps: Vec::new(),
            pending_approval: None,
            final_reply: None,
            error: None,
            started_at_ms: now_ms,
            elapsed_ms: 0,
        };

        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut prev) = guard.take() {
                prev.cancel_flag.store(true, Ordering::SeqCst);
                if let Some(tx) = prev.approval_tx.take() {
                    let _ = tx.send(false);
                }
            }
            *guard = Some(ActiveJobInner {
                snapshot: snap.clone(),
                started_instant: Instant::now(),
                step_started: None,
                cancel_flag: Arc::clone(&cancel_flag),
                approval_tx: None,
            });
        }

        (id, cancel_flag, snap)
    }

    /// Appends a new running step to the active job timeline.
    pub fn begin_step(&self, job_id: &str, label: &str) -> Option<(usize, JobSnapshot)> {
        let mut guard = self.inner.lock().ok()?;
        let active = guard.as_mut()?;
        if active.snapshot.id != job_id {
            return None;
        }
        let idx = active.snapshot.steps.len() + 1;
        active.step_started = Some(Instant::now());
        active.snapshot.status = JobStatus::Running;
        active.snapshot.pending_approval = None;
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        active.snapshot.steps.push(JobStep {
            index: idx,
            label: label.to_string(),
            status: "running".to_string(),
            detail: String::new(),
            elapsed_ms: 0,
        });
        Some((idx, active.snapshot.clone()))
    }

    /// Marks the specified step as `"done"`, `"error"`, or `"denied"`.
    pub fn finish_step(
        &self,
        job_id: &str,
        step_index: usize,
        status: &str,
        detail: &str,
    ) -> Option<JobSnapshot> {
        let mut guard = self.inner.lock().ok()?;
        let active = guard.as_mut()?;
        if active.snapshot.id != job_id {
            return None;
        }
        let step_ms = active
            .step_started
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        if let Some(step) = active
            .snapshot
            .steps
            .iter_mut()
            .find(|s| s.index == step_index)
        {
            step.status = status.to_string();
            step.detail = detail.chars().take(220).collect();
            step.elapsed_ms = step_ms;
        }
        active.snapshot.pending_approval = None;
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        Some(active.snapshot.clone())
    }

    /// Pauses a step in `Review` mode and returns a oneshot receiver resolved by `resolve_approval`.
    pub fn request_approval(
        &self,
        job_id: &str,
        step_index: usize,
        summary: &str,
    ) -> Option<(oneshot::Receiver<bool>, JobSnapshot)> {
        let mut guard = self.inner.lock().ok()?;
        let active = guard.as_mut()?;
        if active.snapshot.id != job_id {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        active.approval_tx = Some(tx);
        active.snapshot.status = JobStatus::WaitingApproval;
        active.snapshot.pending_approval = Some(PendingApproval {
            job_id: job_id.to_string(),
            step_index,
            summary: summary.to_string(),
        });
        if let Some(step) = active
            .snapshot
            .steps
            .iter_mut()
            .find(|s| s.index == step_index)
        {
            step.status = "waiting_approval".to_string();
            step.detail = summary.to_string();
        }
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        Some((rx, active.snapshot.clone()))
    }

    /// Resolves a pending `Review` approval prompt from the frontend UI.
    pub fn resolve_approval(&self, job_id: &str, approved: bool) -> Result<JobSnapshot, String> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "Job manager lock poisoned".to_string())?;
        let active = guard
            .as_mut()
            .ok_or_else(|| "No active job awaiting approval.".to_string())?;
        if active.snapshot.id != job_id {
            return Err("That approval prompt has already expired.".to_string());
        }
        let tx = active
            .approval_tx
            .take()
            .ok_or_else(|| "No pending approval for this job.".to_string())?;
        active.snapshot.pending_approval = None;
        active.snapshot.status = JobStatus::Running;
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        let _ = tx.send(approved);
        Ok(active.snapshot.clone())
    }

    /// Marks the active job as finished (`Completed`, `Failed`, or `Cancelled`).
    pub fn finish_job(
        &self,
        job_id: &str,
        status: JobStatus,
        final_reply: Option<String>,
        error: Option<String>,
    ) -> Option<JobSnapshot> {
        let mut guard = self.inner.lock().ok()?;
        let active = guard.as_mut()?;
        if active.snapshot.id != job_id {
            return None;
        }
        active.approval_tx = None;
        active.snapshot.pending_approval = None;
        active.snapshot.status = status;
        active.snapshot.final_reply = final_reply;
        active.snapshot.error = error;
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        Some(active.snapshot.clone())
    }

    /// Cancels the currently running autonomous job immediately (`Stop` kill switch).
    pub fn cancel_active(&self) -> Option<JobSnapshot> {
        let mut guard = self.inner.lock().ok()?;
        let active = guard.as_mut()?;
        if !matches!(
            active.snapshot.status,
            JobStatus::Running | JobStatus::WaitingApproval
        ) {
            return None;
        }
        active.cancel_flag.store(true, Ordering::SeqCst);
        if let Some(tx) = active.approval_tx.take() {
            let _ = tx.send(false);
        }
        active.snapshot.pending_approval = None;
        active.snapshot.status = JobStatus::Cancelled;
        active.snapshot.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        Some(active.snapshot.clone())
    }

    /// Returns the most recent job snapshot (with live elapsed milliseconds while active).
    pub fn snapshot(&self) -> Option<JobSnapshot> {
        let guard = self.inner.lock().ok()?;
        let active = guard.as_ref()?;
        let mut snap = active.snapshot.clone();
        if matches!(snap.status, JobStatus::Running | JobStatus::WaitingApproval) {
            snap.elapsed_ms = active.started_instant.elapsed().as_millis() as u64;
        }
        Some(snap)
    }
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_store_tracks_steps_approval_and_cancellation() {
        let mgr = JobManager::new();
        let (job_id, cancel_flag, snap) = mgr.start_job("Open my X profile");
        assert_eq!(snap.status, JobStatus::Running);

        let (step1, _) = mgr.begin_step(&job_id, "Open browser: https://x.com").unwrap();
        let snap = mgr
            .finish_step(&job_id, step1, "done", "Loaded x.com")
            .unwrap();
        assert_eq!(snap.steps.len(), 1);
        assert_eq!(snap.steps[0].status, "done");

        let (step2, _) = mgr.begin_step(&job_id, "Run shell: rm demo").unwrap();
        let (mut rx, wait_snap) = mgr
            .request_approval(&job_id, step2, "Run shell: rm demo")
            .unwrap();
        assert_eq!(wait_snap.status, JobStatus::WaitingApproval);
        assert!(wait_snap.pending_approval.is_some());

        let approved_snap = mgr.resolve_approval(&job_id, true).unwrap();
        assert_eq!(approved_snap.status, JobStatus::Running);
        assert_eq!(rx.try_recv().unwrap(), true);

        let cancelled = mgr.cancel_active().unwrap();
        assert_eq!(cancelled.status, JobStatus::Cancelled);
        assert!(cancel_flag.load(Ordering::SeqCst));
    }
}
