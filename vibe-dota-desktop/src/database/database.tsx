import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type DatabaseProps = {
  onBack: () => void;
};

type IngestProgress = {
  phase: string;
  completed: number;
  total: number;
  message: string;
};

const RATE_LIMIT_RETRY_DELAY_MS = 10_000;
const RETRYABLE_RATE_LIMIT_PATTERNS = [
  /429 Too Many Requests.*https:\/\/api\.opendota\.com\/api\/heroes\/\d+\/matchups/,
  /429 Too Many Requests.*https:\/\/api\.opendota\.com\/api\/benchmarks\?hero_id=\d+/,
];

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function isRetryableRateLimitError(message: string) {
  return RETRYABLE_RATE_LIMIT_PATTERNS.some((pattern) => pattern.test(message));
}

function wait(milliseconds: number) {
  return new Promise((resolve) => window.setTimeout(resolve, milliseconds));
}

function Database({ onBack }: DatabaseProps) {
  const isMountedRef = useRef(true);
  const [isUpdating, setIsUpdating] = useState(false);
  const [status, setStatus] = useState("Ready to update all static data.");
  const [progress, setProgress] = useState<IngestProgress | null>(null);

  useEffect(() => {
    isMountedRef.current = true;

    const unlistenPromise = listen<IngestProgress>(
      "ingest-progress",
      (event) => {
        setProgress(event.payload);
        setStatus(event.payload.message);
      },
    );

    return () => {
      isMountedRef.current = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  async function handleUpdateAll() {
    setIsUpdating(true);
    setStatus("Updating all static data...");
    setProgress(null);

    while (isMountedRef.current) {
      try {
        await invoke("update_all");
        setStatus("Update completed.");
        break;
      } catch (error) {
        const message = getErrorMessage(error);

        if (!isRetryableRateLimitError(message)) {
          setStatus(`Update failed: ${message}`);
          break;
        }

        setStatus(
          "OpenDota rate limit reached. Waiting 10 seconds before retrying...",
        );
        await wait(RATE_LIMIT_RETRY_DELAY_MS);
        setStatus("Retrying update after OpenDota rate limit...");
      }
    }

    if (isMountedRef.current) {
      setIsUpdating(false);
    }
  }

  const progressPercent =
    progress && progress.total > 0
      ? Math.min((progress.completed / progress.total) * 100, 100)
      : 0;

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
      {progress && (
        <div className="database-progress">
          <progress value={progressPercent} max={100} />
          <p>
            API cache files: {progress.completed} / {progress.total}
          </p>
        </div>
      )}
      <p>{status}</p>
    </main>
  );
}

export default Database;
