import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type RankBucket = [
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
];

type CounterResult = [number, number];

type CounterViewMode = "heroCountersOthers" | "othersCounterHero";

type HeroInfo = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
};

type CounterHeroBlockProps = {
  heroId: number;
  localizedName?: string;
  winrate: number;
};

function CounterHeroBlock({
  heroId,
  localizedName,
  winrate,
}: CounterHeroBlockProps) {
  const winrateClass =
    winrate >= 0.5
      ? "counter-hero-winrate is-good-rate"
      : "counter-hero-winrate is-bad-rate";

  return (
    <div className="counter-hero-block">
      <span className="counter-hero-id">
        Hero ID: {heroId}
        {localizedName ? ` - ${localizedName}` : ""}
      </span>
      <span className={winrateClass}>
        Winrate: {winrate.toFixed(6)} ({(winrate * 100).toFixed(2)}%)
      </span>
    </div>
  );
}

function parseRankBucket(value: string | null): RankBucket | null {
  if (!value || !/^[01]{8}$/.test(value)) {
    return null;
  }

  return value.split("").map((item) => item === "1") as RankBucket;
}

function Counter() {
  const [results, setResults] = useState<CounterResult[]>([]);
  const [status, setStatus] = useState("Loading counter data...");
  const [heroName, setHeroName] = useState("Selected Hero");
  const [heroNames, setHeroNames] = useState<Record<number, string>>({});
  const [viewMode, setViewMode] =
    useState<CounterViewMode>("heroCountersOthers");

  useEffect(() => {
    let isActive = true;

    async function loadCounterData() {
      const params = new URLSearchParams(window.location.search);
      const heroId = Number(params.get("heroId"));
      const rankBucket = parseRankBucket(params.get("rankBucket"));
      const parsedHeroName = params.get("heroName");

      if (parsedHeroName) {
        setHeroName(parsedHeroName);
      }

      if (!Number.isInteger(heroId) || heroId <= 0 || !rankBucket) {
        setStatus("Invalid Counter window parameters.");
        return;
      }

      try {
        const [counterResults, heroInfo] = await Promise.all([
          invoke<CounterResult[]>("get_sorted_smoothed_winrate_counter", {
            heroId,
            rankBucket,
          }),
          invoke<HeroInfo[]>("get_all_hero_info"),
        ]);

        if (isActive) {
          const nextHeroNames = Object.fromEntries(
            heroInfo.map((hero) => [hero.heroId, hero.localizedName]),
          );

          setHeroNames(nextHeroNames);
          setResults(counterResults);
          setStatus("Counter data loaded.");
        }
      } catch (error) {
        if (isActive) {
          const message = error instanceof Error ? error.message : String(error);
          setStatus(`Failed to load counter data: ${message}`);
        }
      }
    }

    loadCounterData();

    return () => {
      isActive = false;
    };
  }, []);

  const displayedResults =
    viewMode === "heroCountersOthers"
      ? results
      : [...results]
          .reverse()
          .map(([heroId, winrate]) => [heroId, 1 - winrate] as CounterResult);

  return (
    <main className="counter-page">
      <div className="counter-header">
        <h1>Counter</h1>
        <div className="counter-mode-toggle" aria-label="Counter view mode">
          <button
            type="button"
            className={viewMode === "heroCountersOthers" ? "active" : ""}
            onClick={() => setViewMode("heroCountersOthers")}
          >
            Heroes most countered by {heroName}
          </button>
          <button
            type="button"
            className={viewMode === "othersCounterHero" ? "active" : ""}
            onClick={() => setViewMode("othersCounterHero")}
          >
            Heroes that most counter {heroName}
          </button>
        </div>
      </div>
      <p>{status}</p>
      {results.length > 0 && (
        <section className="counter-hero-section">
          <p className="counter-result-count">Results: {results.length}</p>
          <div className="counter-hero-column">
            {displayedResults.map(([heroId, winrate], index) => (
              <CounterHeroBlock
                key={`${heroId}-${index}`}
                heroId={heroId}
                localizedName={heroNames[heroId]}
                winrate={winrate}
              />
            ))}
          </div>
        </section>
      )}
    </main>
  );
}

export default Counter;
