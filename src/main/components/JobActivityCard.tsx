import type { AgentAccessMode, JobSnapshot } from "../../types";

interface JobActivityCardProps {
  job: JobSnapshot | null;
  accessMode: AgentAccessMode;
  onChangeAccessMode: (mode: AgentAccessMode) => void;
  onApprove: (jobId: string, approved: boolean) => void;
  onCancel: () => void;
}

function statusLabel(status: JobSnapshot["status"]): string {
  switch (status) {
    case "running":
      return "Working";
    case "waiting_approval":
      return "Needs Approval";
    case "completed":
      return "Done";
    case "cancelled":
      return "Stopped";
    case "failed":
      return "Failed";
  }
}

export function JobActivityCard({
  job,
  accessMode,
  onChangeAccessMode,
  onApprove,
  onCancel,
}: JobActivityCardProps) {
  if (!job) return null;

  const isRunning =
    job.status === "running" || job.status === "waiting_approval";
  if (!isRunning && job.steps.length === 0 && !job.error) {
    return null;
  }

  const seconds = (job.elapsed_ms / 1000).toFixed(1);

  return (
    <div className={`job-card job-${job.status}`}>
      <div className="job-card-head">
        <div className="job-card-title">
          {isRunning && <span className="loading-dot" />}
          <strong>{statusLabel(job.status)}</strong>
          <span className="job-goal" title={job.goal}>
            {job.goal}
          </span>
        </div>
        <div className="job-card-meta">
          <div className="access-mode-pills" role="group" aria-label="Agent access mode">
            <button
              type="button"
              className={`access-pill ${accessMode === "review" ? "active" : ""}`}
              onClick={() => onChangeAccessMode("review")}
              title="Confirm sensitive actions once"
            >
              Review
            </button>
            <button
              type="button"
              className={`access-pill ${accessMode === "full" ? "active full" : ""}`}
              onClick={() => {
                onChangeAccessMode("full");
                if (job.pending_approval) {
                  onApprove(job.pending_approval.job_id, true);
                }
              }}
              title="Run all steps without confirmation prompts"
            >
              Full Access
            </button>
          </div>
          <span className="job-timer">{seconds}s</span>
          {isRunning && (
            <button
              type="button"
              className="btn btn-danger btn-sm"
              onClick={onCancel}
            >
              Stop
            </button>
          )}
        </div>
      </div>

      {job.pending_approval && (
        <div className="job-approval-box">
          <div className="job-approval-text">
            <strong>Confirm sensitive action:</strong>{" "}
            <span>{job.pending_approval.summary}</span>
          </div>
          <div className="row-actions">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => onApprove(job.pending_approval!.job_id, true)}
            >
              Approve
            </button>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              onClick={() => {
                onChangeAccessMode("full");
                onApprove(job.pending_approval!.job_id, true);
              }}
            >
              Full Access
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => onApprove(job.pending_approval!.job_id, false)}
            >
              Deny
            </button>
          </div>
        </div>
      )}

      {job.steps.length > 0 && (
        <ol className="job-steps">
          {job.steps.map((step) => (
            <li key={step.index} className={`job-step step-${step.status}`}>
              <span className="job-step-icon">
                {step.status === "done"
                  ? "✓"
                  : step.status === "error" || step.status === "denied"
                    ? "✕"
                    : step.status === "waiting_approval"
                      ? "⏸"
                      : "●"}
              </span>
              <div className="job-step-body">
                <span className="job-step-label">{step.label}</span>
                {step.detail && step.detail !== step.label && (
                  <span className="job-step-detail">{step.detail}</span>
                )}
              </div>
              {step.elapsed_ms > 0 && (
                <span className="job-step-ms">
                  {(step.elapsed_ms / 1000).toFixed(1)}s
                </span>
              )}
            </li>
          ))}
        </ol>
      )}
    </div>
  );
}
