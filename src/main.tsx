import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CompanionApp } from "./companion/CompanionApp";
import { MainApp } from "./main/MainApp";

function resolveWindowLabel(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    // Graceful fallback when inspecting the bundle outside a Tauri WebView.
    return "main";
  }
}

const windowLabel = resolveWindowLabel();
document.documentElement.dataset.window = windowLabel;

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {windowLabel === "companion" ? <CompanionApp /> : <MainApp />}
  </React.StrictMode>
);
