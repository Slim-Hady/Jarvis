import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ASSISTANT_STATE_EVENT,
  type AppSnapshot,
  type AssistantState,
  type OrbGeometry,
} from "../types";
import { JarvisOrb } from "../components/JarvisOrb";
import "./companion.css";

const ORB_MIN_SIZE = 120;
const ORB_MAX_SIZE = 420;
const WHEEL_STEP_PX = 16;

function clampSize(val: number): number {
  return Math.max(ORB_MIN_SIZE, Math.min(ORB_MAX_SIZE, Math.round(val)));
}

/**
 * Optional floating HUD orb overlay (`companion` window).
 *
 * Controls:
 * - Drag anywhere on screen (live Wayland layer-shell margins or native OS drag).
 * - Resize via mouse scroll wheel OR the bottom-right rim handle on hover (120-420 px).
 * - Double-click to open the main desktop app (single click ignored so dragging never stops Jarvis).
 */
export function CompanionApp() {
  const [state, setState] = useState<AssistantState>({ kind: "sleeping" });
  const [orbSize, setOrbSize] = useState<number>(220);
  const [layerShell, setLayerShell] = useState<boolean>(false);
  const [isDragging, setIsDragging] = useState<boolean>(false);
  const [isResizing, setIsResizing] = useState<boolean>(false);

  const orbSizeRef = useRef<number>(220);
  const saveTimerRef = useRef<number | null>(null);

  const scheduleSaveGeometry = useCallback(() => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
    }
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null;
      void invoke("save_orb_geometry").catch(() => {});
    }, 300);
  }, []);

  const applyOrbSize = useCallback(
    (nextSize: number, saveImmediately = false) => {
      const clamped = clampSize(nextSize);
      orbSizeRef.current = clamped;
      setOrbSize(clamped);
      void invoke<OrbGeometry>("set_floating_orb_size", { size: clamped }).catch(
        () => {}
      );
      if (saveImmediately) {
        void invoke("save_orb_geometry").catch(() => {});
      } else {
        scheduleSaveGeometry();
      }
    },
    [scheduleSaveGeometry]
  );

  useEffect(() => {
    let active = true;

    invoke<AppSnapshot>("get_snapshot")
      .then((snap) => {
        if (!active) return;
        setState(snap.state);
        const s = clampSize(snap.config.orb_size || 220);
        orbSizeRef.current = s;
        setOrbSize(s);
      })
      .catch(() => {});

    invoke<OrbGeometry>("get_orb_geometry")
      .then((geom) => {
        if (!active) return;
        setLayerShell(geom.layer_shell);
        const s = clampSize(geom.size || 220);
        orbSizeRef.current = s;
        setOrbSize(s);
      })
      .catch(() => {});

    const unlistenStatePromise = listen<AssistantState>(
      ASSISTANT_STATE_EVENT,
      (event) => {
        setState(event.payload);
      }
    );

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        void invoke("stop_assistant");
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      active = false;
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
      window.removeEventListener("keydown", onKeyDown);
      void unlistenStatePromise.then((fn) => fn());
    };
  }, []);

  // Drag-and-drop handler: uses live Wayland layer-shell margins when active,
  // or native OS startDragging() on X11/Windows.
  const handleOrbMouseDown = (event: React.MouseEvent) => {
    if (event.button !== 0) return;
    event.preventDefault();

    if (!layerShell) {
      setIsDragging(true);
      const onUp = () => {
        setIsDragging(false);
        window.removeEventListener("mouseup", onUp);
        void invoke("save_orb_geometry").catch(() => {});
      };
      window.addEventListener("mouseup", onUp);
      void getCurrentWindow()
        .startDragging()
        .catch(() => {});
      return;
    }

    // Wayland gtk-layer-shell drag: pace IPC by 1 compositor frame so pointer-local
    // deltas never double-count or jitter.
    setIsDragging(true);
    const anchorX = event.clientX;
    const anchorY = event.clientY;
    let inFlight = false;
    let ended = false;

    const onMove = (moveEvent: MouseEvent) => {
      if (ended || inFlight) return;
      const dx = Math.round(moveEvent.clientX - anchorX);
      const dy = Math.round(moveEvent.clientY - anchorY);
      if (dx === 0 && dy === 0) return;

      inFlight = true;
      void invoke<OrbGeometry>("move_floating_orb_by", { dx, dy })
        .catch(() => {})
        .finally(() => {
          window.requestAnimationFrame(() => {
            inFlight = false;
          });
        });
    };

    const onUp = () => {
      ended = true;
      setIsDragging(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      void invoke("save_orb_geometry").catch(() => {});
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Bottom-right rim drag-to-resize handle
  const handleResizeMouseDown = (event: React.MouseEvent) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    event.preventDefault();

    setIsResizing(true);
    const startX = event.screenX;
    const startY = event.screenY;
    const startClientX = event.clientX;
    const startClientY = event.clientY;
    const startSize = orbSizeRef.current;

    const onMove = (moveEvent: MouseEvent) => {
      // Use screen delta when available, falling back to client delta on Wayland.
      const sdx = moveEvent.screenX - startX;
      const sdy = moveEvent.screenY - startY;
      const cdx = moveEvent.clientX - startClientX;
      const cdy = moveEvent.clientY - startClientY;
      const delta =
        sdx !== 0 || sdy !== 0 ? Math.max(sdx, sdy) : Math.max(cdx, cdy);
      applyOrbSize(startSize + delta, false);
    };

    const onUp = () => {
      setIsResizing(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      void invoke("save_orb_geometry").catch(() => {});
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Scroll wheel anywhere over the orb smoothly grows/shrinks it
  const handleWheel = (event: React.WheelEvent) => {
    event.preventDefault();
    const delta = event.deltaY < 0 ? WHEEL_STEP_PX : -WHEEL_STEP_PX;
    applyOrbSize(orbSizeRef.current + delta, false);
  };

  const handleDoubleClick = () => {
    void invoke("open_main_window").catch(() => {});
  };

  return (
    <div
      className={`orb-overlay-root ${isDragging ? "dragging" : ""} ${isResizing ? "resizing" : ""}`}
      onMouseDown={handleOrbMouseDown}
      onDoubleClick={handleDoubleClick}
      onWheel={handleWheel}
    >
      <JarvisOrb
        state={state}
        size={Math.max(96, orbSize - 16)}
        title="Drag to move · Scroll or drag corner to resize · Double-click to open"
      />

      <div
        className="orb-resize-handle"
        onMouseDown={handleResizeMouseDown}
        onDoubleClick={(e) => e.stopPropagation()}
        title="Drag to resize"
        aria-label="Resize HUD orb"
      >
        <svg
          viewBox="0 0 24 24"
          width="16"
          height="16"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.2"
          strokeLinecap="round"
        >
          <path d="M16 4 A 12 12 0 0 1 4 16" transform="rotate(180 12 12)" />
          <path d="M19 9 A 10 10 0 0 1 9 19" />
        </svg>
      </div>
    </div>
  );
}
