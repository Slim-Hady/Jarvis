import { useEffect, useState } from "react";
import type { AssistantState } from "../types";
import "./jarvis-orb.css";

interface JarvisOrbProps {
  state: AssistantState;
  size?: number;
  onClick?: () => void;
  title?: string;
}

const WAVE_BAR_COUNT = 32;
const WAVE_BARS = Array.from({ length: WAVE_BAR_COUNT }, (_, idx) => {
  const angleDeg = (idx * 360) / WAVE_BAR_COUNT;
  // Static varied heights preserve the Iron Man HUD silhouette without running 32 concurrent SVG keyframes (`ADR-UI-08`).
  const height = 9 + ((idx * 7) % 5) * 2.5;
  return { idx, angleDeg, height };
});

/**
 * Shared Iron Man J.A.R.V.I.S. holographic orbital core with radial voice
 * waveform ring. Pauses all CSS animations whenever hidden/minimized (`ADR-UI-08`).
 */
export function JarvisOrb({
  state,
  size = 272,
  onClick,
  title,
}: JarvisOrbProps) {
  const [hidden, setHidden] = useState(
    () => typeof document !== "undefined" && document.hidden
  );

  useEffect(() => {
    const sync = () => setHidden(document.hidden);
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);

  const isSpeaking = state.kind === "speaking" && !hidden;
  const isActive = state.kind !== "sleeping";

  return (
    <button
      type="button"
      className={`hud-core-btn core-state-${state.kind}${hidden ? " orb-paused" : ""}`}
      onClick={onClick}
      title={title}
    >
      <svg
        className="hud-svg"
        viewBox="0 0 300 300"
        width={size}
        height={size}
        aria-hidden="true"
      >
        <defs>
          <radialGradient id="coreGlow" cx="50%" cy="50%" r="50%">
            <stop offset="0%" stopColor="currentColor" stopOpacity="0.48" />
            <stop offset="52%" stopColor="currentColor" stopOpacity="0.14" />
            <stop offset="100%" stopColor="currentColor" stopOpacity="0" />
          </radialGradient>
        </defs>

        <circle cx="150" cy="150" r="136" fill="url(#coreGlow)" />

        {isSpeaking && (
          <circle
            className="sonar-wave"
            cx="150"
            cy="150"
            r="66"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
          />
        )}

        <circle
          className="ring-outer"
          cx="150"
          cy="150"
          r="122"
          fill="none"
          stroke="currentColor"
          strokeOpacity="0.32"
          strokeWidth="1.5"
          strokeDasharray="24 10 6 10"
        />

        <g
          className={`hud-wave-bars ${
            isSpeaking ? "talking" : isActive ? "listening" : ""
          }`}
        >
          {WAVE_BARS.map((bar) => (
            <g key={bar.idx} transform={`rotate(${bar.angleDeg} 150 150)`}>
              <rect
                className="wave-bar"
                x="148.5"
                y={51 - bar.height}
                width="3"
                height={bar.height}
                rx="1.5"
                fill="currentColor"
              />
            </g>
          ))}
        </g>

        <circle
          className="ring-mid"
          cx="150"
          cy="150"
          r="92"
          fill="none"
          stroke="currentColor"
          strokeOpacity="0.65"
          strokeWidth="2.4"
          strokeDasharray="58 22 18 22"
        />

        <circle
          className="ring-inner"
          cx="150"
          cy="150"
          r="64"
          fill="none"
          stroke="currentColor"
          strokeOpacity="0.85"
          strokeWidth="1.5"
          strokeDasharray="10 6"
        />

        <circle
          className="core-center"
          cx="150"
          cy="150"
          r="34"
          fill="currentColor"
          fillOpacity="0.16"
          stroke="currentColor"
          strokeWidth="2"
        />
        <circle
          className="core-nucleus"
          cx="150"
          cy="150"
          r="12"
          fill="currentColor"
        />
      </svg>
    </button>
  );
}
