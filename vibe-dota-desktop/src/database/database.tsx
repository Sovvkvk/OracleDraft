import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type DatabaseProps = {
  onBack: () => void;
};

function Database({ onBack }: DatabaseProps) {
  const [isUpdating, setIsUpdating] = useState(false);
  const [status, setStatus] = useState("Ready to update all static data.");

  async function handleUpdateAll() {
    setIsUpdating(true);
    setStatus("Updating all static data...");

    try {
      await invoke("update_all");
      setStatus("Update completed.");
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setStatus(`Update failed: ${message}`);
    } finally {
      setIsUpdating(false);
    }
  }

  return (
    <main className="container">
      <h1>This is the Database page</h1>
      <p>We can plan the database page layout here next.</p>
      <div className="row">
        <button type="button" onClick={handleUpdateAll} disabled={isUpdating}>
          {isUpdating ? "Updating..." : "Update All"}
        </button>
        <button type="button" onClick={onBack}>
          Back to App
        </button>
      </div>
      <p>{status}</p>
    </main>
  );
}

export default Database;
