import {
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  HERO_SELECTED_EVENT,
  type HeroSelectedPayload,
  type SelectedHero,
} from "../hero_picker/hero_picker_events";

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

type PlayerDetailPrefetch = {
  heroes: BackendHeroInfo[];
  heroPool: HeroPoolItem[];
  wardMap: WardMap;
  heroWinrateGroups: [
    HeroWinrateResult[],
    HeroWinrateResult[],
    HeroWinrateResult[],
  ];
};

type PlayerTeam = "radiant" | "dire";

type PlayerSlotState = {
  slotNumber: number;
  team: PlayerTeam;
  selectedHero: SelectedHero | null;
  query: string;
  searchResults: PlayerSearchResult[];
  selectedPlayer: PlayerProfile | null;
  recentMatches: GameMatch[];
  prefetchedDetail: PlayerDetailPrefetch | null;
  isSearching: boolean;
  isLoadingPlayer: boolean;
  error: string;
};

type HeroContextMenu = {
  heroId: number;
  x: number;
  y: number;
};

type SelectedHeroContextMenu = {
  slotNumber: number;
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
  onOpenHeroPicker: (
    slotNumber: number,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) => Promise<void>;
  onOpenSelectedHeroContextMenu: (
    slotNumber: number,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) => void;
  onClear: (slotNumber: number) => Promise<void>;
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

type BpPoolSession = {
  poolId: string;
  rankBucket: RankBucket;
  pending: Promise<void>;
};

function createInitialPlayerSlot(slotNumber: number): PlayerSlotState {
  return {
    slotNumber,
    team: slotNumber <= 5 ? "radiant" : "dire",
    selectedHero: null,
    query: "",
    searchResults: [],
    selectedPlayer: null,
    recentMatches: [],
    prefetchedDetail: null,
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

function getRankIndex(rankTier: number | null) {
  if (!rankTier) {
    return 0;
  }

  const tier = Math.floor(rankTier / 10);
  return Math.min(Math.max(tier - 1, 0), 7);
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
  onOpenHeroPicker,
  onOpenSelectedHeroContextMenu,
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
    <div className="rank-player-slot" data-team={slot.team}>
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
                onClick={() => void onClear(slot.slotNumber)}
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

      <button
        className={`rank-player-hero-button${slot.selectedHero ? " has-hero" : ""}`}
        type="button"
        aria-label={`player ${slot.slotNumber} hero`}
        title={
          slot.selectedHero
            ? `${slot.selectedHero.localizedName} | click to change`
            : `Select player ${slot.slotNumber} hero`
        }
        onClick={(event) => void onOpenHeroPicker(slot.slotNumber, event)}
        onContextMenu={(event) => {
          if (slot.selectedHero) {
            onOpenSelectedHeroContextMenu(slot.slotNumber, event);
          }
        }}
      >
        {slot.selectedHero ? (
          <>
            <span className="rank-player-hero-name">
              {slot.selectedHero.localizedName}
            </span>
            <span className="rank-player-hero-id">
              H{slot.selectedHero.heroId}
            </span>
          </>
        ) : (
          "Hero"
        )}
      </button>
    </div>
  );
}

function Rank({ onBack }: RankProps) {
  const rankBucketMenuRef = useRef<HTMLDivElement>(null);
  const heroContextMenuRef = useRef<HTMLDivElement>(null);
  const selectedHeroContextMenuRef = useRef<HTMLDivElement>(null);
  const [rankBucketMenuOpen, setRankBucketMenuOpen] = useState(false);
  const [heroContextMenu, setHeroContextMenu] =
    useState<HeroContextMenu | null>(null);
  const [selectedHeroContextMenu, setSelectedHeroContextMenu] =
    useState<SelectedHeroContextMenu | null>(null);
  const [rank_bucket, setRankBucket] = useState<RankBucket>([
    false,
    false,
    false,
    false,
    false,
    false,
    true,
    false,
  ]);
  const initialRankBucketRef = useRef(rank_bucket);
  const bpPoolSessionRef = useRef<BpPoolSession | null>(null);
  const [bpPoolError, setBpPoolError] = useState("");
  const [playerSlots, setPlayerSlots] = useState<PlayerSlotState[]>(
    createInitialPlayerSlots,
  );
  const [heroes, setHeroes] = useState<HeroInfo[]>([]);
  const [heroLoadError, setHeroLoadError] = useState("");
  const [counterWindowError, setCounterWindowError] = useState("");
  const [heroPickerWindowError, setHeroPickerWindowError] = useState("");

  useEffect(() => {
    const unlistenPromise = listen<HeroSelectedPayload>(
      HERO_SELECTED_EVENT,
      (event) => {
        const { slotNumber, hero } = event.payload;

        if (slotNumber < 1 || slotNumber > 10) {
          return;
        }

        const session = bpPoolSessionRef.current;

        if (!session) {
          setBpPoolError("BP pool is not initialized.");
          return;
        }

        const team: PlayerTeam = slotNumber <= 5 ? "radiant" : "dire";
        const position = (slotNumber - 1) % 5;
        session.pending = session.pending
          .catch(() => undefined)
          .then(() =>
            invoke<void>("select_bp_pool_hero", {
              poolId: session.poolId,
              heroId: hero.heroId,
              team,
              position,
            }),
          );

        void session.pending.then(
          () => {
            if (bpPoolSessionRef.current !== session) {
              return;
            }

            setPlayerSlots((current) =>
              current.map((slot) =>
                slot.slotNumber === slotNumber
                  ? { ...slot, selectedHero: hero }
                  : slot,
              ),
            );
            setBpPoolError("");
          },
          (error) => {
            if (bpPoolSessionRef.current === session) {
              setBpPoolError(`Failed to select hero: ${getErrorMessage(error)}`);
            }
          },
        );
      },
    );

    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(() => {
    const poolId = window.crypto.randomUUID();
    const rankBucket = initialRankBucketRef.current;
    const session: BpPoolSession = {
      poolId,
      rankBucket,
      pending: invoke<void>("create_bp_pool", { poolId, rankBucket }),
    };
    bpPoolSessionRef.current = session;

    void session.pending.catch((error) => {
      if (bpPoolSessionRef.current === session) {
        setBpPoolError(getErrorMessage(error));
      }
    });

    return () => {
      bpPoolSessionRef.current = null;
      void session.pending
        .catch(() => undefined)
        .then(() => invoke<void>("remove_bp_pool", { poolId }))
        .catch((error) => {
          console.error("Failed to release BP pool:", error);
        });
    };
  }, []);

  useEffect(() => {
    const session = bpPoolSessionRef.current;

    if (!session || session.rankBucket === rank_bucket) {
      return;
    }

    session.rankBucket = rank_bucket;
    // Keep resets after creation and in the same order as checkbox changes.
    session.pending = session.pending
      .catch(() => undefined)
      .then(() =>
        invoke<void>("reset_bp_pool", {
          poolId: session.poolId,
          rankBucket: rank_bucket,
        }),
      );

    void session.pending.then(
      () => {
        if (
          bpPoolSessionRef.current === session &&
          session.rankBucket === rank_bucket
        ) {
          setPlayerSlots((current) =>
            current.map((slot) => ({ ...slot, selectedHero: null })),
          );
          setBpPoolError("");
        }
      },
      (error) => {
        if (
          bpPoolSessionRef.current === session &&
          session.rankBucket === rank_bucket
        ) {
          setBpPoolError(getErrorMessage(error));
        }
      },
    );
  }, [rank_bucket]);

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

  useEffect(() => {
    if (!selectedHeroContextMenu) {
      return;
    }

    function closeSelectedHeroContextMenu(event: MouseEvent) {
      if (!selectedHeroContextMenuRef.current?.contains(event.target as Node)) {
        setSelectedHeroContextMenu(null);
      }
    }

    function closeSelectedHeroContextMenuOnEscape(event: KeyboardEvent) {
      if (event.key === "Escape") {
        setSelectedHeroContextMenu(null);
      }
    }

    document.addEventListener("mousedown", closeSelectedHeroContextMenu);
    document.addEventListener("keydown", closeSelectedHeroContextMenuOnEscape);
    return () => {
      document.removeEventListener("mousedown", closeSelectedHeroContextMenu);
      document.removeEventListener(
        "keydown",
        closeSelectedHeroContextMenuOnEscape,
      );
    };
  }, [selectedHeroContextMenu]);

  function toggleRankBucket(index: number) {
    setRankBucket((current) => {
      const next = [...current] as RankBucket;
      next[index] = !next[index];
      return next;
    });
  }

  function clearAllPickedHeroes() {
    setSelectedHeroContextMenu(null);
    const session = bpPoolSessionRef.current;

    if (!session) {
      setBpPoolError("BP pool is not initialized.");
      return;
    }

    session.pending = session.pending
      .catch(() => undefined)
      .then(() =>
        invoke<void>("reset_bp_pool", {
          poolId: session.poolId,
          rankBucket: rank_bucket,
        }),
      );

    void session.pending.then(
      () => {
        if (bpPoolSessionRef.current !== session) {
          return;
        }

        setPlayerSlots((current) =>
          current.map((slot) => ({ ...slot, selectedHero: null })),
        );
        setBpPoolError("");
      },
      (error) => {
        if (bpPoolSessionRef.current === session) {
          setBpPoolError(`Failed to clear heroes: ${getErrorMessage(error)}`);
        }
      },
    );
  }

  function openHeroContextMenu(
    hero: HeroInfo,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) {
    event.preventDefault();
    setSelectedHeroContextMenu(null);
    setHeroContextMenu({
      heroId: hero.heroId,
      x: Math.min(event.clientX, window.innerWidth - 132),
      y: Math.min(event.clientY, window.innerHeight - 58),
    });
  }

  function openSelectedHeroContextMenu(
    slotNumber: number,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) {
    event.preventDefault();
    setHeroContextMenu(null);
    setSelectedHeroContextMenu({
      slotNumber,
      x: Math.min(event.clientX, window.innerWidth - 132),
      y: Math.min(event.clientY, window.innerHeight - 58),
    });
  }

  function unpickSelectedHero(slotNumber: number) {
    setSelectedHeroContextMenu(null);
    const session = bpPoolSessionRef.current;

    if (!session) {
      setBpPoolError("BP pool is not initialized.");
      return;
    }

    const team: PlayerTeam = slotNumber <= 5 ? "radiant" : "dire";
    const position = (slotNumber - 1) % 5;
    session.pending = session.pending
      .catch(() => undefined)
      .then(() =>
        invoke<void>("unpick_bp_pool_hero", {
          poolId: session.poolId,
          team,
          position,
        }),
      );

    void session.pending.then(
      () => {
        if (bpPoolSessionRef.current !== session) {
          return;
        }

        setPlayerSlots((current) =>
          current.map((slot) =>
            slot.slotNumber === slotNumber
              ? { ...slot, selectedHero: null }
              : slot,
          ),
        );
        setBpPoolError("");
      },
      (error) => {
        if (bpPoolSessionRef.current === session) {
          setBpPoolError(`Failed to unpick hero: ${getErrorMessage(error)}`);
        }
      },
    );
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
      const [
        player,
        recentMatches,
        loadedHeroes,
        loadedHeroPool,
        loadedWardMap,
      ] = await Promise.all([
        invoke<PlayerProfile>("serch_player", { id: accountId }),
        invoke<GameMatch[]>("recent_matches", { id: accountId }),
        invoke<BackendHeroInfo[]>("get_all_hero_info"),
        invoke<HeroPoolItem[]>("search_hero_pool", { id: accountId }),
        invoke<WardMap>("search_ward_map", { id: accountId }),
      ]);
      const loadedHeroWinrateGroups = await invoke<
        [HeroWinrateResult[], HeroWinrateResult[], HeroWinrateResult[]]
      >("get_sorted_hero_winrate", {
        allHero: loadedHeroPool,
        rank: getRankIndex(player.rank_tier),
      });

      const session = bpPoolSessionRef.current;
      if (!session) {
        throw new Error("BP pool is not initialized.");
      }

      const team: PlayerTeam = slotNumber <= 5 ? "radiant" : "dire";
      const selectedAccountId = player.account_id ?? accountId;
      const addPlayerOperation = session.pending
        .catch(() => undefined)
        .then(() =>
          invoke<void>("add_bp_pool_player", {
            poolId: session.poolId,
            accountId: selectedAccountId,
            heroPool: loadedHeroPool,
            team,
          }),
        );
      session.pending = addPlayerOperation;
      await addPlayerOperation;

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
        prefetchedDetail: {
          heroes: loadedHeroes,
          heroPool: loadedHeroPool,
          wardMap: loadedWardMap,
          heroWinrateGroups: loadedHeroWinrateGroups,
        },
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

  async function clearPlayerSlot(slotNumber: number) {
    const slot = playerSlots.find((item) => item.slotNumber === slotNumber);
    const accountId = slot?.selectedPlayer?.account_id;
    const session = bpPoolSessionRef.current;

    if (!slot || !accountId) {
      updatePlayerSlot(slotNumber, () => createInitialPlayerSlot(slotNumber));
      return;
    }

    if (!session) {
      updatePlayerSlot(slotNumber, (current) => ({
        ...current,
        error: "BP pool is not initialized.",
      }));
      return;
    }

    const removePlayerOperation = session.pending
      .catch(() => undefined)
      .then(() =>
        invoke<void>("remove_bp_pool_player", {
          poolId: session.poolId,
          accountId,
          team: slot.team,
        }),
      );
    session.pending = removePlayerOperation;

    try {
      await removePlayerOperation;
      if (bpPoolSessionRef.current === session) {
        updatePlayerSlot(slotNumber, () => createInitialPlayerSlot(slotNumber));
      }
    } catch (error) {
      if (bpPoolSessionRef.current === session) {
        updatePlayerSlot(slotNumber, (current) => ({
          ...current,
          error: `Failed to remove player: ${getErrorMessage(error)}`,
        }));
      }
    }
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

  async function openHeroPickerWindow(
    slotNumber: number,
    event: ReactMouseEvent<HTMLButtonElement>,
  ) {
    // Capture pointer and element geometry before the first await. React only
    // guarantees currentTarget while the click handler is executing.
    const buttonBounds = event.currentTarget.getBoundingClientRect();
    const windowOffsetX = event.screenX - event.clientX;
    const windowOffsetY = event.screenY - event.clientY;
    const session = bpPoolSessionRef.current;
    const playerId = playerSlots.find(
      (slot) => slot.slotNumber === slotNumber,
    )?.selectedPlayer?.account_id ?? 0;

    if (!session) {
      setHeroPickerWindowError("BP pool is not initialized.");
      return;
    }

    try {
      await session.pending;
    } catch (error) {
      setHeroPickerWindowError(getErrorMessage(error));
      return;
    }

    const team: PlayerTeam = slotNumber <= 5 ? "radiant" : "dire";
    const position = (slotNumber - 1) % 5;
    const screenWithOffsets = window.screen as Screen & {
      availLeft?: number;
      availTop?: number;
    };
    const availableLeft = screenWithOffsets.availLeft ?? 0;
    const availableTop = screenWithOffsets.availTop ?? 0;
    const pickerWidth = 620;
    const pickerHeight = 520;
    const buttonLeft = windowOffsetX + buttonBounds.left;
    const buttonRight = windowOffsetX + buttonBounds.right;
    const buttonTop = windowOffsetY + buttonBounds.top;
    const preferredX = slotNumber <= 5
      ? buttonRight + 12
      : buttonLeft - pickerWidth - 12;
    const x = Math.max(
      availableLeft,
      Math.min(
        preferredX,
        availableLeft + window.screen.availWidth - pickerWidth,
      ),
    );
    const y = Math.max(
      availableTop,
      Math.min(
        buttonTop,
        availableTop + window.screen.availHeight - pickerHeight,
      ),
    );
    const label = `hero-picker-${slotNumber}`;
    const existingWindow = await WebviewWindow.getByLabel(label);

    if (existingWindow) {
      await existingWindow.show();
      await existingWindow.setFocus();
      return;
    }

    setHeroPickerWindowError("");
    const pickerParams = new URLSearchParams({
      view: "hero-picker",
      slotNumber: String(slotNumber),
      poolId: session.poolId,
      team,
      position: String(position),
      playerId: String(playerId),
    });
    const heroPickerWindow = new WebviewWindow(label, {
      url: `/?${pickerParams.toString()}`,
      title: `Select Hero - Player ${slotNumber}`,
      width: pickerWidth,
      height: pickerHeight,
      minWidth: 460,
      minHeight: 380,
      x: Math.round(x),
      y: Math.round(y),
      resizable: true,
      focus: true,
    });

    heroPickerWindow.once("tauri://error", (event) => {
      setHeroPickerWindowError(String(event.payload));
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
            {rank_bucket.slice(0, 7).map((checked, index) => (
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
        <button
          className="rank-clear-button"
          type="button"
          onClick={clearAllPickedHeroes}
        >
          Clear
        </button>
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
                onOpenHeroPicker={openHeroPickerWindow}
                onOpenSelectedHeroContextMenu={openSelectedHeroContextMenu}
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
        {bpPoolError && (
          <p role="alert">Failed to synchronize BP pool: {bpPoolError}</p>
        )}
        {heroPickerWindowError && (
          <p role="alert">
            Failed to open Hero Picker: {heroPickerWindowError}
          </p>
        )}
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
      {selectedHeroContextMenu && (
        <div
          className="rank-hero-context-menu"
          ref={selectedHeroContextMenuRef}
          style={{
            left: selectedHeroContextMenu.x,
            top: selectedHeroContextMenu.y,
          }}
        >
          <button
            type="button"
            onClick={() =>
              unpickSelectedHero(selectedHeroContextMenu.slotNumber)
            }
          >
            Unpick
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
