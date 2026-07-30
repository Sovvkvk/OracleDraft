import {
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";

type RankProps = {
  onBack: () => void;
};

type BackendHeroInfo = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
};

type HeroInfo = BackendHeroInfo & {
  ban: boolean;
};

type PlayerSearchResult = [number, string];

type PlayerProfile = {
  rank_tier: number | null;
  account_id: number | null;
  personaname: string | null;
  avatarfull: string | null;
};

type GameMatch = {
  match_id: number;
};

type PlayerSlotState = {
  slotNumber: number;
  query: string;
  searchResults: PlayerSearchResult[];
  selectedPlayer: PlayerProfile | null;
  recentMatches: GameMatch[];
  isSearching: boolean;
  isLoadingPlayer: boolean;
  error: string;
};

type HeroContextMenu = {
  heroId: number;
  x: number;
  y: number;
};

type HeroCellProps = {
  hero: HeroInfo;
  onSelect: (hero: HeroInfo) => Promise<void>;
  onOpenContextMenu: (
    hero: HeroInfo,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) => void;
};

type PlayerSlotProps = {
  slot: PlayerSlotState;
  onQueryChange: (slotNumber: number, query: string) => void;
  onSearch: (slotNumber: number) => Promise<void>;
  onSelectResult: (
    slotNumber: number,
    result: PlayerSearchResult,
  ) => Promise<void>;
  onOpenDetail: (player: PlayerProfile) => Promise<void>;
  onClear: (slotNumber: number) => void;
};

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

function createInitialPlayerSlot(slotNumber: number): PlayerSlotState {
  return {
    slotNumber,
    query: "",
    searchResults: [],
    selectedPlayer: null,
    recentMatches: [],
    isSearching: false,
    isLoadingPlayer: false,
    error: "",
  };
}

function createInitialPlayerSlots() {
  return Array.from({ length: 10 }, (_, index) =>
    createInitialPlayerSlot(index + 1),
  );
}

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function HeroCell({ hero, onSelect, onOpenContextMenu }: HeroCellProps) {
  return (
    <button
      type="button"
      className={`rank-hero-slot${hero.ban ? " is-banned" : ""}`}
      title={`${hero.ban ? "Banned | " : ""}${hero.localizedName} | ${hero.primaryAttr} | ${hero.attackType}`}
      onClick={() => void onSelect(hero)}
      onContextMenu={(event) => onOpenContextMenu(hero, event)}
    >
      <span className="rank-hero-name">{hero.localizedName}</span>
      <span className="rank-hero-id">H{hero.heroId}</span>
      {hero.ban && <span className="rank-hero-ban-badge">BANNED</span>}
    </button>
  );
}

function PlayerSlot({
  slot,
  onQueryChange,
  onSearch,
  onSelectResult,
  onOpenDetail,
  onClear,
}: PlayerSlotProps) {
  const selectedPlayer = slot.selectedPlayer;
  const selectedAvatar = selectedPlayer?.avatarfull;
  const selectedName = selectedPlayer?.personaname || "Selected Player";
  const selectedId = selectedPlayer?.account_id ?? slot.slotNumber;
  const canSearch = slot.query.trim().length > 0 && !slot.isSearching;

  function handleSearchKeyDown(event: ReactKeyboardEvent<HTMLInputElement>) {
    if (event.key === "Enter" && canSearch) {
      void onSearch(slot.slotNumber);
    }
  }

  return (
    <div className="rank-player-slot">
      <div className="rank-player-panel">
        {selectedPlayer ? (
          <div className="rank-selected-player-card">
            <div className="rank-selected-player-main">
              <span className="rank-selected-player-name">{selectedName}</span>
              <span className="rank-selected-player-id">ID {selectedId}</span>
            </div>
            <div className="rank-selected-player-actions">
              <button
                className="rank-player-detail-button"
                type="button"
                onClick={() => void onOpenDetail(selectedPlayer)}
              >
                Detail
              </button>
              <button
                className="rank-player-clear-button"
                type="button"
                onClick={() => onClear(slot.slotNumber)}
              >
                Change
              </button>
            </div>
          </div>
        ) : (
          <>
            <div className="rank-player-search-row">
              <input
                className="rank-player-search-input"
                type="text"
                value={slot.query}
                placeholder={`Search player ${slot.slotNumber}`}
                onChange={(event) =>
                  onQueryChange(slot.slotNumber, event.target.value)
                }
                onKeyDown={handleSearchKeyDown}
              />
              <button
                className="rank-player-search-button"
                type="button"
                disabled={!canSearch}
                onClick={() => void onSearch(slot.slotNumber)}
              >
                {slot.isSearching ? "..." : "Search"}
              </button>
            </div>

            {slot.searchResults.length > 0 && (
              <div className="rank-player-results">
                {slot.searchResults.map((result) => {
                  const [accountId, avatarfull] = result;

                  return (
                    <button
                      className="rank-player-result"
                      type="button"
                      key={accountId}
                      onClick={() =>
                        void onSelectResult(slot.slotNumber, result)
                      }
                    >
                      <span className="rank-player-result-avatar">
                        {avatarfull ? (
                          <img src={avatarfull} alt="" />
                        ) : (
                          <span>No Avatar</span>
                        )}
                      </span>
                      <span className="rank-player-result-id">
                        ID {accountId}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
          </>
        )}

        {slot.isLoadingPlayer && (
          <p className="rank-player-status">Loading player...</p>
        )}
        {slot.error && <p className="rank-player-error">{slot.error}</p>}
      </div>

      <div
        className={`rank-avatar-slot${selectedAvatar ? " has-avatar" : ""}`}
        aria-label={`player avatar ${slot.slotNumber}`}
      >
        {selectedAvatar ? (
          <img src={selectedAvatar} alt={`${selectedName} avatar`} />
        ) : (
          <span>Avatar</span>
        )}
      </div>
    </div>
  );
}

function Rank({ onBack }: RankProps) {
  const rankBucketMenuRef = useRef<HTMLDivElement>(null);
  const heroContextMenuRef = useRef<HTMLDivElement>(null);
  const [rankBucketMenuOpen, setRankBucketMenuOpen] = useState(false);
  const [heroContextMenu, setHeroContextMenu] =
    useState<HeroContextMenu | null>(null);
  const [rank_bucket, setRankBucket] = useState<RankBucket>([
    false,
    false,
    false,
    false,
    false,
    false,
    false,
    false,
  ]);
  const [playerSlots, setPlayerSlots] = useState<PlayerSlotState[]>(
    createInitialPlayerSlots,
  );
  const [heroes, setHeroes] = useState<HeroInfo[]>([]);
  const [heroLoadError, setHeroLoadError] = useState("");
  const [counterWindowError, setCounterWindowError] = useState("");

  useEffect(() => {
    let isActive = true;

    async function loadHeroes() {
      try {
        const heroInfo = await invoke<BackendHeroInfo[]>("get_all_hero_info");

        if (isActive) {
          setHeroes(heroInfo.map((hero) => ({ ...hero, ban: false })));
          setHeroLoadError("");
        }
      } catch (error) {
        if (isActive) {
          const message = error instanceof Error ? error.message : String(error);
          setHeroLoadError(message);
        }
      }
    }

    loadHeroes();

    return () => {
      isActive = false;
    };
  }, []);

  useEffect(() => {
    if (!rankBucketMenuOpen) {
      return;
    }

    function closeRankBucketMenu(event: MouseEvent) {
      if (!rankBucketMenuRef.current?.contains(event.target as Node)) {
        setRankBucketMenuOpen(false);
      }
    }

    document.addEventListener("mousedown", closeRankBucketMenu);
    return () => document.removeEventListener("mousedown", closeRankBucketMenu);
  }, [rankBucketMenuOpen]);

  useEffect(() => {
    if (!heroContextMenu) {
      return;
    }

    function closeHeroContextMenu(event: MouseEvent) {
      if (!heroContextMenuRef.current?.contains(event.target as Node)) {
        setHeroContextMenu(null);
      }
    }

    function closeHeroContextMenuOnEscape(event: KeyboardEvent) {
      if (event.key === "Escape") {
        setHeroContextMenu(null);
      }
    }

    document.addEventListener("mousedown", closeHeroContextMenu);
    document.addEventListener("keydown", closeHeroContextMenuOnEscape);
    return () => {
      document.removeEventListener("mousedown", closeHeroContextMenu);
      document.removeEventListener("keydown", closeHeroContextMenuOnEscape);
    };
  }, [heroContextMenu]);

  function toggleRankBucket(index: number) {
    setRankBucket((current) => {
      const next = [...current] as RankBucket;
      next[index] = !next[index];
      return next;
    });
  }

  function openHeroContextMenu(
    hero: HeroInfo,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) {
    event.preventDefault();
    setHeroContextMenu({
      heroId: hero.heroId,
      x: Math.min(event.clientX, window.innerWidth - 132),
      y: Math.min(event.clientY, window.innerHeight - 58),
    });
  }

  function toggleHeroBan(heroId: number) {
    setHeroes((current) =>
      current.map((hero) =>
        hero.heroId === heroId ? { ...hero, ban: !hero.ban } : hero,
      ),
    );
    setHeroContextMenu(null);
  }

  function updatePlayerSlot(
    slotNumber: number,
    updater: (slot: PlayerSlotState) => PlayerSlotState,
  ) {
    setPlayerSlots((current) =>
      current.map((slot) =>
        slot.slotNumber === slotNumber ? updater(slot) : slot,
      ),
    );
  }

  function changePlayerQuery(slotNumber: number, query: string) {
    updatePlayerSlot(slotNumber, (slot) => ({
      ...slot,
      query,
      searchResults: [],
      error: "",
    }));
  }

  async function searchPlayerSlot(slotNumber: number) {
    const slot = playerSlots.find((item) => item.slotNumber === slotNumber);
    const query = slot?.query.trim();

    if (!query) {
      return;
    }

    updatePlayerSlot(slotNumber, (current) => ({
      ...current,
      isSearching: true,
      searchResults: [],
      error: "",
    }));

    try {
      const results = await invoke<PlayerSearchResult[]>("search_personname", {
        name: query,
      });

      setPlayerSlots((current) =>
        current.map((item) => {
          if (item.slotNumber !== slotNumber || item.query.trim() !== query) {
            return item;
          }

          return {
            ...item,
            isSearching: false,
            searchResults: results,
            error:
              results.length === 0
                ? "No matching players found."
                : "",
          };
        }),
      );
    } catch (error) {
      updatePlayerSlot(slotNumber, (current) => ({
        ...current,
        isSearching: false,
        error: `Search failed: ${getErrorMessage(error)}`,
      }));
    }
  }

  async function selectPlayerSearchResult(
    slotNumber: number,
    result: PlayerSearchResult,
  ) {
    const [accountId, searchAvatar] = result;

    updatePlayerSlot(slotNumber, (slot) => ({
      ...slot,
      isLoadingPlayer: true,
      searchResults: [],
      error: "",
    }));

    try {
      const [player, recentMatches] = await Promise.all([
        invoke<PlayerProfile>("serch_player", { id: accountId }),
        invoke<GameMatch[]>("recent_matches", { id: accountId }),
      ]);

      const selectedPlayer: PlayerProfile = {
        rank_tier: player.rank_tier ?? null,
        account_id: player.account_id ?? accountId,
        personaname: player.personaname ?? `Player ${accountId}`,
        avatarfull: player.avatarfull || searchAvatar || null,
      };

      updatePlayerSlot(slotNumber, (slot) => ({
        ...slot,
        query: "",
        selectedPlayer,
        recentMatches,
        isLoadingPlayer: false,
        error: "",
      }));
    } catch (error) {
      updatePlayerSlot(slotNumber, (slot) => ({
        ...slot,
        isLoadingPlayer: false,
        error: `Failed to load player: ${getErrorMessage(error)}`,
      }));
    }
  }

  function clearPlayerSlot(slotNumber: number) {
    updatePlayerSlot(slotNumber, () => createInitialPlayerSlot(slotNumber));
  }

  async function openPlayerDetailWindow(player: PlayerProfile) {
    const accountId = player.account_id;

    if (!accountId) {
      return;
    }

    const label = `player-detail-${accountId}`;
    const existingWindow = await WebviewWindow.getByLabel(label);

    if (existingWindow) {
      await existingWindow.show();
      await existingWindow.setFocus();
      return;
    }

    const encodedPlayerName = encodeURIComponent(
      player.personaname ?? `Player ${accountId}`,
    );

    const detailWindow = new WebviewWindow(label, {
      url: `/?view=player-detail&playerId=${accountId}&playerName=${encodedPlayerName}`,
      title: `Player Detail - ${player.personaname ?? accountId}`,
      width: 620,
      height: 760,
      minWidth: 460,
      minHeight: 560,
      center: true,
      resizable: true,
      focus: true,
    });

    detailWindow.once("tauri://error", (event) => {
      setCounterWindowError(String(event.payload));
    });
  }

  async function openCounterWindow(hero: HeroInfo) {
    const label = `counter-${hero.heroId}`;
    const existingWindow = await WebviewWindow.getByLabel(label);

    if (existingWindow) {
      await existingWindow.show();
      await existingWindow.setFocus();
      return;
    }

    setCounterWindowError("");
    const encodedRankBucket = rank_bucket
      .map((selected) => (selected ? "1" : "0"))
      .join("");
    const encodedHeroName = encodeURIComponent(hero.localizedName);
    const counterWindow = new WebviewWindow(label, {
      url: `/?view=counter&heroId=${hero.heroId}&rankBucket=${encodedRankBucket}&heroName=${encodedHeroName}`,
      title: `Counter - ${hero.localizedName}`,
      width: 560,
      height: 760,
      minWidth: 420,
      minHeight: 520,
      center: true,
      resizable: true,
      focus: true,
    });

    counterWindow.once("tauri://error", (event) => {
      setCounterWindowError(String(event.payload));
    });
  }

  const contextMenuHero = heroContextMenu
    ? heroes.find((hero) => hero.heroId === heroContextMenu.heroId)
    : undefined;
  const playerColumns = [playerSlots.slice(0, 5), playerSlots.slice(5, 10)];

  return (
    <main className="container">
      <div className="rank-bucket-control" ref={rankBucketMenuRef}>
        <button
          className="rank-bucket-trigger"
          type="button"
          aria-expanded={rankBucketMenuOpen}
          aria-controls="rank-bucket-menu"
          onClick={() => setRankBucketMenuOpen((isOpen) => !isOpen)}
        >
          Rank Bucket
        </button>

        {rankBucketMenuOpen && (
          <div className="rank-bucket-menu" id="rank-bucket-menu">
            {rank_bucket.map((checked, index) => (
              <label className="rank-bucket-option" key={index + 1}>
                <input
                  type="checkbox"
                  checked={checked}
                  onChange={() => toggleRankBucket(index)}
                />
                <span>{index + 1}</span>
              </label>
            ))}
          </div>
        )}
      </div>

      <h1>This is the Rank page</h1>
      <div className="rank-top-row">
        {playerColumns.map((column, columnIndex) => (
          <div
            className={`rank-player-column${columnIndex === 1 ? " is-right-side" : ""}`}
            key={columnIndex}
          >
            {column.map((slot) => (
              <PlayerSlot
                key={slot.slotNumber}
                slot={slot}
                onQueryChange={changePlayerQuery}
                onSearch={searchPlayerSlot}
                onSelectResult={selectPlayerSearchResult}
                onOpenDetail={openPlayerDetailWindow}
                onClear={clearPlayerSlot}
              />
            ))}
          </div>
        ))}
      </div>
      <div className="rank-hero-section">
        <p className="rank-section-title">Hero Matrix ({heroes.length})</p>
        <div className="rank-hero-grid">
          {heroes.map((hero) => (
            <HeroCell
              key={hero.heroId}
              hero={hero}
              onSelect={openCounterWindow}
              onOpenContextMenu={openHeroContextMenu}
            />
          ))}
        </div>
        {heroLoadError && <p>Failed to load heroes: {heroLoadError}</p>}
        {counterWindowError && <p>Failed to open Counter: {counterWindowError}</p>}
      </div>
      {heroContextMenu && contextMenuHero && (
        <div
          className="rank-hero-context-menu"
          ref={heroContextMenuRef}
          style={{ left: heroContextMenu.x, top: heroContextMenu.y }}
        >
          <button
            type="button"
            onClick={() => toggleHeroBan(contextMenuHero.heroId)}
          >
            {contextMenuHero.ban ? "Unban" : "Ban"}
          </button>
        </div>
      )}
      <p>We can build the rank-related UI here next.</p>
      <button type="button" onClick={onBack}>
        Back to App
      </button>
    </main>
  );
}

export default Rank;
