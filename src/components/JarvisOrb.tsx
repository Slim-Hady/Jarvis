import type { CSSProperties } from "react";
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
  const delaySec = ((idx * 0.07) % 0.9).toFixed(2);
  const scalePeak = (1.6 + ((idx * 7) % 5) * 0.32).toFixed(2);
  return { idx, angleDeg, delaySec, scalePeak };
});

/**
 * Shared Iron Man J.A.R.V.I.S. holographic orbital core with radial voice
 * waveform bars and concentric sonar rings. Used on both the Home HUD and
 * the optional floating desktop orb overlay.
 */
export function JarvisOrb({
  state,
  size = 272,
  onClick,
  title,
}: JarvisOrbProps) {
  const showVoiceWaves = state.kind === "speaking" || state.kind === "listening";

  return (
    <button
      type="button"
      className={`hud-core-btn core-state-${state.kind}`}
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

        {showVoiceWaves && (
          <g className="hud-sonar-waves">
            <circle
              className="sonar-wave sonar-1"
              cx="150"
              cy="150"
              r="66"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.6"
            />
            <circle
              className="sonar-wave sonar-2"
              cx="150"
              cy="150"
              r="66"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.4"
            />
            <circle
              className="sonar-wave sonar-3"
              cx="150"
              cy="150"
              r="66"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.2"
            />
          </g>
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
            state.kind === "speaking"
              ? "talking"
              : showVoiceWaves
              ? "listening"
              : ""
          }`}
        >
          {WAVE_BARS.map((bar) => (
            <g key={bar.idx} transform={`rotate(${bar.angleDeg} 150 150)`}>
              <rect
                className="wave-bar"
                x="148.5"
                y="40"
                width="3"
                height="11"
                rx="1.5"
                fill="currentColor"
                style={
                  {
                    animationDelay: `${bar.delaySec}s`,
                    ["--peak" as string]: bar.scalePeak,
                  } as CSSProperties
                }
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
