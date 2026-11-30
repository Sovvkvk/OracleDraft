import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type PlayerProfile = {
  rank_tier: number | null;
  account_id: number | null;
  personaname: string | null;
  avatarfull: string | null;
};

type HeroInfo = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
};

type GameMatch = {
  match_id: number;
  player_slot: number | null;
  radiant_win: boolean | null;
  start_time: number | null;
  hero_id: number | null;
  kills: number | null;
  deaths: number | null;
  assists: number | null;
  duration: number | null;
};

type HeroPoolItem = {
  hero_id: number;
  last_played: number;
  games: number;
  win: number;
  with_games: number;
  with_win: number;
  against_games: number;
  against_win: number;
};

type WardMap = {
  obs: Record<string, Record<string, number>>;
  sen: Record<string, Record<string, number>>;
};

type HeroWinrateResult = [number, number];

type HeroPoolViewMode =
  | "hero_pool"
  | "favorite_ally_hero"
  | "least_favorite_enemy_hero";

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function formatRankTier(rankTier: number | null) {
  return rankTier ? `Rank ${rankTier}` : "Rank unknown";
}

function formatDuration(seconds: number | null) {
  if (!seconds) {
    return "Unknown duration";
  }

  const minutes = Math.floor(seconds / 60);
  const remainingSeconds = seconds % 60;

  return `${minutes}:${remainingSeconds.toString().padStart(2, "0")}`;
}

function formatMatchDate(startTime: number | null) {
  if (!startTime) {
    return "Unknown date";
  }

  return new Date(startTime * 1000).toLocaleDateString();
}

function getMatchResult(match: GameMatch) {
  if (match.player_slot === null || match.radiant_win === null) {
    return "Unknown";
  }

  const playerIsRadiant = match.player_slot < 128;
  return playerIsRadiant === match.radiant_win ? "Win" : "Loss";
}

function getRankIndex(rankTier: number | null) {
  if (!rankTier) {
    return 0;
  }

  const tier = Math.floor(rankTier / 10);
  return Math.min(Math.max(tier - 1, 0), 7);
}

function formatWinrate(winrate: number) {
  return `${(winrate * 100).toFixed(2)}%`;
}

function getHeroPoolRateLabel(mode: HeroPoolViewMode) {
  return mode === "least_favorite_enemy_hero" ? "lossrate" : "winrate";
}

function getHeroPoolRateClass(mode: HeroPoolViewMode, rate: number) {
  const isHigh = rate > 0.5;
  const shouldUseBlue =
    mode === "least_favorite_enemy_hero" ? !isHigh : isHigh;

  return shouldUseBlue ? " is-good-rate" : " is-bad-rate";
}

function PlayerDetail() {
  const [player, setPlayer] = useState<PlayerProfile | null>(null);
  const [matches, setMatches] = useState<GameMatch[]>([]);
  const [heroPool, setHeroPool] = useState<HeroPoolItem[]>([]);
  const [wardMap, setWardMap] = useState<WardMap | null>(null);
  const [heroWinrateGroups, setHeroWinrateGroups] = useState<
    [HeroWinrateResult[], HeroWinrateResult[], HeroWinrateResult[]]
  >([[], [], []]);
  const [heroPoolViewMode, setHeroPoolViewMode] =
    useState<HeroPoolViewMode>("hero_pool");
  const [heroNames, setHeroNames] = useState<Record<number, string>>({});
  const [status, setStatus] = useState("Loading player detail...");

  useEffect(() => {
    let isActive = true;

    async function loadPlayerDetail() {
      const params = new URLSearchParams(window.location.search);
      const playerId = Number(params.get("playerId"));

      if (!Number.isInteger(playerId) || playerId <= 0) {
        setStatus("Invalid player detail window parameters.");
        return;
      }

      try {
        const [
          loadedPlayer,
          loadedMatches,
          loadedHeroes,
          loadedHeroPool,
          loadedWardMap,
        ] = await Promise.all([
            invoke<PlayerProfile>("serch_player", { id: playerId }),
            invoke<GameMatch[]>("recent_matches", { id: playerId }),
            invoke<HeroInfo[]>("get_all_hero_info"),
            invoke<HeroPoolItem[]>("search_hero_pool", { id: playerId }),
            invoke<WardMap>("search_ward_map", { id: playerId }),
          ]);
        const loadedHeroWinrateGroups = await invoke<
          [HeroWinrateResult[], HeroWinrateResult[], HeroWinrateResult[]]
        >("get_sorted_hero_winrate", {
          allHero: loadedHeroPool,
          rank: getRankIndex(loadedPlayer.rank_tier),
        });

        if (isActive) {
          const nextHeroNames = Object.fromEntries(
            loadedHeroes.map((hero) => [hero.heroId, hero.localizedName]),
          );

          setPlayer(loadedPlayer);
          setMatches(loadedMatches);
          setHeroPool(loadedHeroPool);
          setWardMap(loadedWardMap);
          setHeroWinrateGroups(loadedHeroWinrateGroups);
          setHeroNames(nextHeroNames);
          setStatus("Player detail loaded.");
        }
      } catch (error) {
        if (isActive) {
          setStatus(`Failed to load player detail: ${getErrorMessage(error)}`);
        }
      }
    }

    loadPlayerDetail();

    return () => {
      isActive = false;
    };
  }, []);

  const params = new URLSearchParams(window.location.search);
  const fallbackName = params.get("playerName") || "Player Detail";
  const displayName = player?.personaname || fallbackName;
  const displayId = player?.account_id ?? params.get("playerId");
  const heroPoolViewOptions: Array<{
    label: HeroPoolViewMode;
    index: 0 | 1 | 2;
  }> = [
    { label: "hero_pool", index: 0 },
    { label: "favorite_ally_hero", index: 1 },
    { label: "least_favorite_enemy_hero", index: 2 },
  ];
  const selectedHeroPoolOption = heroPoolViewOptions.find(
    (option) => option.label === heroPoolViewMode,
  );
  const selectedHeroWinrates = selectedHeroPoolOption
    ? heroWinrateGroups[selectedHeroPoolOption.index]
    : [];

  return (
    <main className="player-detail-page">
      <header className="player-detail-header">
        <div className="player-detail-avatar">
          {player?.avatarfull ? (
            <img src={player.avatarfull} alt={`${displayName} avatar`} />
          ) : (
            <span>Avatar</span>
          )}
        </div>
        <div className="player-detail-title">
          <h1>{displayName}</h1>
          <p>ID {displayId}</p>
          <p>{formatRankTier(player?.rank_tier ?? null)}</p>
        </div>
      </header>

      <p className="player-detail-status">{status}</p>
      {wardMap && (
        <p className="player-detail-ward-map-status">Ward map loaded.</p>
      )}

      <section className="player-detail-section">
        <div className="player-detail-content">
          <div className="player-detail-history-panel">
            <h2>Recent Matches ({matches.length})</h2>
            <div className="player-detail-match-list">
              {matches.slice(0, 20).map((match) => {
                const result = getMatchResult(match);
                const resultClass =
                  result === "Win"
                    ? " is-win"
                    : result === "Loss"
                      ? " is-loss"
                      : "";
                const heroId = match.hero_id;
                const heroName =
                  heroId === null ? "Unknown hero" : heroNames[heroId];

                return (
                  <div
                    className={`player-detail-match${resultClass}`}
                    key={match.match_id}
                  >
                    <div className="player-detail-match-main">
                      <span className="player-detail-match-hero">
                        {heroName ?? "Unknown hero"}
                      </span>
                      <span className="player-detail-match-result">
                        {result}
                      </span>
                    </div>
                    <div className="player-detail-match-meta">
                      <span>{formatMatchDate(match.start_time)}</span>
                      <span>
                        KDA {match.kills ?? 0}/{match.deaths ?? 0}/
                        {match.assists ?? 0}
                      </span>
                      <span>{formatDuration(match.duration)}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          <aside className="player-detail-hero-pool-panel">
            <h2>Hero Pool</h2>
            <div className="player-detail-hero-pool-options">
              {heroPoolViewOptions.map((option) => (
                <label
                  className="player-detail-hero-pool-option"
                  key={option.label}
                >
                  <input
                    type="radio"
                    name="hero-pool-view"
                    checked={heroPoolViewMode === option.label}
                    onChange={() => setHeroPoolViewMode(option.label)}
                  />
                  <span>{option.label}</span>
                </label>
              ))}
            </div>
            <p>Loaded {heroPool.length} heroes.</p>
            <div className="player-detail-hero-winrate-list">
              {selectedHeroWinrates.map(([heroId, winrate]) => (
                <div className="player-detail-hero-winrate" key={heroId}>
                  <span>{heroNames[heroId] ?? `Hero ${heroId}`}</span>
                  <span
                    className={`player-detail-hero-rate${getHeroPoolRateClass(
                      heroPoolViewMode,
                      winrate,
                    )}`}
                  >
                    {getHeroPoolRateLabel(heroPoolViewMode)}{" "}
                    {formatWinrate(winrate)}
                  </span>
                </div>
              ))}
            </div>
          </aside>
        </div>
      </section>
    </main>
  );
}

export default PlayerDetail;
