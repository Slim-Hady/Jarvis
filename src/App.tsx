import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

function App() {
  const [status, setStatus] = useState<string>("Idle");

  async function checkBackend() {
    try {
      const reply = await invoke<string>("ping");
      setStatus(reply);
    } catch (err) {
      setStatus(`Error: ${String(err)}`);
    }
  }

  return (
    <main className="container">
      <h1>Jarvis</h1>
      <p className="subtitle">Voice-first personal desktop agent</p>
      <div className="status-card">
        <span className="label">Backend status:</span>
        <span className="value">{status}</span>
      </div>
      <button type="button" onClick={checkBackend}>
        Ping Rust Backend
      </button>
    </main>
  );
}

export default App;
