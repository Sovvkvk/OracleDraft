import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";

type DatabaseProps = {
  onClose: () => void;
};

type IngestProgress = {
  phase: string;
  completed: number;
  total: number;
  message: string;
};

type StratzStatsUpdateResult = {
  rowCount: number;
  week: number;
};

type HeroSynergyUpdateResult = {
  rowCount: number;
  week: number;
};

const RATE_LIMIT_RETRY_DELAY_MS = 10_000;
const LAST_DATABASE_UPDATE_KEY = "oracle-draft:last-full-database-update";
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

function readLastDatabaseUpdate() {
  try {
    const value = window.localStorage.getItem(LAST_DATABASE_UPDATE_KEY);
    return value && Number.isFinite(Date.parse(value)) ? value : null;
  } catch {
    return null;
  }
}

function Database({ onClose }: DatabaseProps) {
  const [token, setToken] = useState("");
  const [isUpdating, setIsUpdating] = useState(false);
  const [hasFinishedUpdateRun, setHasFinishedUpdateRun] = useState(false);
  const [status, setStatus] = useState("Ready to update data.");
  const [progress, setProgress] = useState<IngestProgress | null>(null);
  const [lastDatabaseUpdate, setLastDatabaseUpdate] = useState<string | null>(
    readLastDatabaseUpdate,
  );

  useEffect(() => {
    const unlistenPromise = listen<IngestProgress>("ingest-progress", (event) => {
      setProgress(event.payload);
      setStatus(event.payload.message);
    });

    function closeOnEscape(event: KeyboardEvent) {
      if (event.key === "Escape" && !isUpdating) {
        onClose();
      }
    }

    document.addEventListener("keydown", closeOnEscape);
    return () => {
      document.removeEventListener("keydown", closeOnEscape);
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [isUpdating, onClose]);

  async function handleUpdateAllData() {
    const stratzToken = token.trim();
    if (!stratzToken || isUpdating) {
      return;
    }

    setIsUpdating(true);
    setProgress(null);
    const failures: string[] = [];
    const results: string[] = [];

    setStatus("Updating hero positions from STRATZ...");
    try {
      const rowCount = await invoke<number>("update_hero_position", {
        token: stratzToken,
      });
      results.push(`Hero positions updated (${rowCount.toLocaleString()} rows)`);
    } catch (error) {
      failures.push(`Hero positions: ${getErrorMessage(error)}`);
    }

    setProgress(null);
    setStatus("Updating hero matchups from STRATZ...");
    try {
      const result = await invoke<StratzStatsUpdateResult>(
        "update_hero_matchups",
        { token: stratzToken },
      );
      results.push(
        `Hero matchups updated (${result.rowCount.toLocaleString()} rows, week ${result.week})`,
      );
    } catch (error) {
      failures.push(`Hero matchups: ${getErrorMessage(error)}`);
    }

    setProgress(null);
    setStatus("Updating OpenDota static data...");
    while (true) {
      try {
        await invoke("update_all");
        results.push("OpenDota data updated");
        break;
      } catch (error) {
        const message = getErrorMessage(error);
        if (!isRetryableRateLimitError(message)) {
          failures.push(`OpenDota update: ${message}`);
          break;
        }

        setStatus("OpenDota rate limit reached. Retrying in 10 seconds...");
        await wait(RATE_LIMIT_RETRY_DELAY_MS);
        setStatus("Retrying OpenDota update...");
      }
    }

    setProgress(null);
    setStatus("Updating hero synergies from STRATZ...");
    try {
      const result = await invoke<HeroSynergyUpdateResult>(
        "update_hero_synergies",
        { token: stratzToken },
      );
      results.push(
        `Hero synergies updated (${result.rowCount.toLocaleString()} rows, week ${result.week})`,
      );
    } catch (error) {
      failures.push(`Hero synergies: ${getErrorMessage(error)}`);
    }

    setProgress(null);
    setStatus("Updating hero rank stats from STRATZ...");
    try {
      const result = await invoke<StratzStatsUpdateResult>(
        "update_hero_rank_stats",
        { token: stratzToken },
      );
      results.push(
        `Hero rank stats updated (${result.rowCount.toLocaleString()} rows, week ${result.week})`,
      );
    } catch (error) {
      failures.push(`Hero rank stats: ${getErrorMessage(error)}`);
    }

    setProgress(null);
    if (failures.length > 0) {
      setStatus(
        `Finished with ${failures.length} error(s). ${[...results, ...failures].join("; ")}`,
      );
    } else {
      const updatedAt = new Date().toISOString();
      try {
        window.localStorage.setItem(LAST_DATABASE_UPDATE_KEY, updatedAt);
      } catch {
        // Keep the in-session timestamp even when persistent storage is unavailable.
      }
      setLastDatabaseUpdate(updatedAt);
      setStatus(`All updates completed. ${results.join("; ")}`);
    }
    setHasFinishedUpdateRun(true);
    setIsUpdating(false);
  }

  const progressPercent =
    progress && progress.total > 0
      ? Math.min((progress.completed / progress.total) * 100, 100)
      : 0;

  return (
    <div
      className="database-dialog-overlay"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !isUpdating) {
          onClose();
        }
      }}
    >
      <section
        className="database-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="database-dialog-title"
      >
        <header className="database-dialog-header">
          <h2 id="database-dialog-title">Update Database</h2>
          <button
            className="database-dialog-close"
            type="button"
            aria-label="Close database dialog"
            title="Close"
            disabled={isUpdating}
            onClick={onClose}
          >
            ×
          </button>
        </header>

        <label className="database-dialog-token-label" htmlFor="stratz-token">
          STRATZ token
        </label>
        <p className="database-dialog-token-hint">
          Log in at{" "}
          <a
            href="https://stratz.com/api"
            onClick={(event) => {
              event.preventDefault();
              void openUrl("https://stratz.com/api").catch((error) => {
                setStatus(`Failed to open STRATZ API page: ${getErrorMessage(error)}`);
              });
            }}
          >
            stratz.com/api
          </a>{" "}
          to get your token.
        </p>
        <input
          id="stratz-token"
          className="database-dialog-token"
          type="password"
          value={token}
          onChange={(event) => setToken(event.target.value)}
          autoComplete="off"
          spellCheck={false}
          disabled={isUpdating}
        />

        <p className="database-dialog-last-updated">
          Last full database update: {" "}
          {lastDatabaseUpdate
            ? new Date(lastDatabaseUpdate).toLocaleString()
            : "Not recorded"}
        </p>

        {progress && (
          <div className="database-dialog-progress">
            <progress value={progressPercent} max={100} />
            <span>
              {progress.completed} / {progress.total}
            </span>
          </div>
        )}

        <p className={`database-dialog-status${isUpdating ? " is-busy" : ""}`}>
          {status}
        </p>

        <button
          className="database-dialog-submit"
          type="button"
          disabled={isUpdating || (!hasFinishedUpdateRun && !token.trim())}
          onClick={() => {
            if (hasFinishedUpdateRun) {
              onClose();
            } else {
              void handleUpdateAllData();
            }
          }}
        >
          {isUpdating
            ? "Updating..."
            : hasFinishedUpdateRun
              ? "Close"
              : "Run All Updates"}
        </button>
      </section>
    </div>
  );
}

export default Database;
