import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  COUNTER_PANEL_UPDATED_EVENT,
  type CounterPanelPayload,
  type CounterPanelRankBucket,
} from "./counter_panel_events";

type CounterResult = [number, number];
type CounterViewMode = "heroCountersOthers" | "othersCounterHero";

type HeroInfo = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
};

function parseRankBucket(value: string | null): CounterPanelRankBucket | null {
  if (!value || !/^[01]{8}$/.test(value)) {
    return null;
  }

  return value.split("").map((item) => item === "1") as CounterPanelRankBucket;
}

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function CounterPanel() {
  const params = new URLSearchParams(window.location.search);
  const initialPayload: CounterPanelPayload = {
    heroId: Number(params.get("heroId")),
    heroName: params.get("heroName") || "Selected Hero",
    rankBucket: parseRankBucket(params.get("rankBucket")) ?? [
      false,
      false,
      false,
      false,
      false,
      false,
      true,
      true,
    ],
  };
  const [payload, setPayload] = useState(initialPayload);
  const [results, setResults] = useState<CounterResult[]>([]);
  const [heroNames, setHeroNames] = useState<Record<number, string>>({});
  const [viewMode, setViewMode] = useState<CounterViewMode>(
    "heroCountersOthers",
  );
  const [status, setStatus] = useState("Loading counter data...");

  useEffect(() => {
    let active = true;

    async function loadCounterData(nextPayload: CounterPanelPayload) {
      if (!Number.isInteger(nextPayload.heroId) || nextPayload.heroId <= 0) {
        setStatus("Invalid Counter parameters.");
        return;
      }

      setPayload(nextPayload);
      setResults([]);
      setStatus("Loading counter data...");

      try {
        const [counterResults, heroInfo] = await Promise.all([
          invoke<CounterResult[]>("get_sorted_smoothed_winrate_counter", {
            heroId: nextPayload.heroId,
            rankBucket: nextPayload.rankBucket,
          }),
          invoke<HeroInfo[]>("get_all_hero_info"),
        ]);

        if (active) {
          setResults(counterResults);
          setHeroNames(
            Object.fromEntries(
              heroInfo.map((hero) => [hero.heroId, hero.localizedName]),
            ),
          );
          setStatus("Counter data loaded.");
        }
      } catch (error) {
        if (active) {
          setStatus(`Failed to load counter data: ${getErrorMessage(error)}`);
        }
      }
    }

    void loadCounterData(initialPayload);
    const unlistenPromise = listen<CounterPanelPayload>(
      COUNTER_PANEL_UPDATED_EVENT,
      (event) => void loadCounterData(event.payload),
    );

    return () => {
      active = false;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const displayedResults =
    viewMode === "heroCountersOthers"
      ? results
      : [...results]
          .reverse()
          .map(([heroId, winrate]) => [heroId, 1 - winrate] as CounterResult);

  return (
    <main className="counter-panel-page">
      <header className="counter-panel-header">
        <div>
          <span>Counter Analysis</span>
          <h1>{payload.heroName}</h1>
        </div>
        <button
          type="button"
          aria-label="Close counter panel"
          title="Close"
          onClick={() => void getCurrentWindow().close()}
        >
          ×
        </button>
      </header>

      <div className="counter-panel-mode-toggle">
        <button
          className={viewMode === "heroCountersOthers" ? "active" : ""}
          type="button"
          onClick={() => setViewMode("heroCountersOthers")}
        >
          {payload.heroName} counters
        </button>
        <button
          className={viewMode === "othersCounterHero" ? "active" : ""}
          type="button"
          onClick={() => setViewMode("othersCounterHero")}
        >
          Counters {payload.heroName}
        </button>
      </div>

      <p className="counter-panel-status">{status}</p>

      {results.length > 0 && (
        <div className="counter-panel-list">
          {displayedResults.slice(0, 20).map(([heroId, winrate], index) => (
            <div className="counter-panel-item" key={`${heroId}-${index}`}>
              <span>#{index + 1}</span>
              <strong>{heroNames[heroId] ?? `Hero ${heroId}`}</strong>
              <small className={winrate >= 0.5 ? "is-good" : "is-bad"}>
                {(winrate * 100).toFixed(2)}%
              </small>
            </div>
          ))}
        </div>
      )}
    </main>
  );
}

export default CounterPanel;
