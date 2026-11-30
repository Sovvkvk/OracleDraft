import {
  type KeyboardEvent as ReactKeyboardEvent,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { LogicalPosition } from "@tauri-apps/api/dpi";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  createBpPool,
  releaseBpPool,
  type RankBucket,
} from "../bp_pool/bp_pool_lifecycle";
import {
  COUNTER_PANEL_UPDATED_EVENT,
  type CounterPanelPayload,
} from "../counter_panel/counter_panel_events";
import Database from "../database/database";
import {
  applyManualRoleChange,
  resolveTeamSlotRoles,
  routeLineupToSlots,
} from "./player_slot_routing";

type Team = "radiant" | "dire";
type DraftAction = "pick" | "ban";
type SequencePreset = "default" | "dire-first";
const COUNTER_PANEL_LABEL = "bp-counter-panel";

type PlayerSearchResult = [number, string];

type HeroInfo = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
  img: string;
  icon: string;
};

type PlayerProfile = {
  rank_tier: number | null;
  account_id: number | null;
  personaname: string | null;
  avatarfull: string | null;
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

type DraftOperation = {
  team: Team;
  action: DraftAction;
};

type DraftStatus = {
  step: number;
  totalSteps: number;
  currentTeam: Team | null;
  currentAction: DraftAction | null;
  complete: boolean;
  sequence: DraftOperation[];
  radiant: number[];
  dire: number[];
  radiantPositions: (number | null)[];
  direPositions: (number | null)[];
  radiantBans: number[];
  direBans: number[];
};

type MctsChoice = {
  heroId: number;
  visits: number;
  meanValue: number;
  prior: number;
  localUtility: number;
  baseUtility: number;
  positionAdjustment: number;
};

type MctsReport = {
  iterations: number;
  nodes: number;
  choices: MctsChoice[];
};

type TeamEvaluation = {
  totalScore: number;
  utility: number;
  heroStrengthUtility: number;
  synergyUtility: number;
  counterUtility: number;
  playerUtility: number;
  positionLogSum: number;
  positionScore: number;
  positionFitScore: number;
};

type DraftEvaluation = {
  radiant: TeamEvaluation;
  dire: TeamEvaluation;
  advantage: number;
  radiantValue: number;
  radiantWinProbability: number;
};

type PlayerPositionInference = {
  probabilities: number[];
  preferredPosition: number | null;
};

type DraftPlayerSlot = {
  team: Team;
  position: number;
  query: string;
  searchResults: PlayerSearchResult[];
  selectedPlayer: PlayerProfile | null;
  preferredPositions: number[] | null;
  manualRole: number | null;
  isSearching: boolean;
  isLoading: boolean;
  error: string;
};

const DEFAULT_RANK_BUCKET: RankBucket = [
  false,
  false,
  false,
  false,
  false,
  false,
  true,
  true,
];

const MIN_SEARCH_ITERATIONS = 100;
const DEFAULT_SEARCH_ITERATIONS = 10_000;
const MAX_SEARCH_ITERATIONS = 100_000;

const SEARCH_CONFIG = {
  iterations: DEFAULT_SEARCH_ITERATIONS,
  cPuct: 1.5,
  priorTemperature: 1,
  uniformPriorMix: 0.1,
  valueScale: 0.12,
};

function clampSearchIterations(rawValue: string): number | null {
  const cleaned = rawValue.replace(/[,\s]/g, "");
  if (!/^\d+$/.test(cleaned)) {
    return null;
  }
  const parsed = Number.parseInt(cleaned, 10);
  if (!Number.isSafeInteger(parsed)) {
    return null;
  }
  return Math.min(MAX_SEARCH_ITERATIONS, Math.max(MIN_SEARCH_ITERATIONS, parsed));
}

const DEFAULT_VISIBLE_RECOMMENDATIONS = 12;

function formatSigned(value: number, digits = 3) {
  const fixed = value.toFixed(digits);
  return value >= 0 ? `+${fixed}` : fixed;
}

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function teamLabel(team: Team | null) {
  return team === "radiant" ? "Radiant" : team === "dire" ? "Dire" : "-";
}

function actionLabel(action: DraftAction | null) {
  return action === "pick" ? "Pick" : action === "ban" ? "Ban" : "Complete";
}

function createPlayerSlots(team: Team) {
  return Array.from({ length: 5 }, (_, position): DraftPlayerSlot => ({
    team,
    position,
    query: "",
    searchResults: [],
    selectedPlayer: null,
    preferredPositions: null,
    manualRole: null,
    isSearching: false,
    isLoading: false,
    error: "",
  }));
}

type DraftPlayerSlotViewProps = {
  slot: DraftPlayerSlot;
  hero: HeroInfo | undefined;
  assignedPosition: number | undefined;
  effectiveRole: number | null;
  isPositionTentative: boolean;
  onQueryChange: (team: Team, position: number, query: string) => void;
  onDismissSearchResults: (team: Team, position: number) => void;
  onRoleChange: (team: Team, position: number, nextRole: number | null) => void;
  onSearch: (team: Team, position: number) => Promise<void>;
  onSelectPlayer: (
    team: Team,
    position: number,
    result: PlayerSearchResult,
  ) => Promise<void>;
  onChangePlayer: (team: Team, position: number) => Promise<void>;
  onOpenDetail: (player: PlayerProfile) => Promise<void>;
  onOpenCounterPanel: (hero: HeroInfo) => Promise<void>;
};

function DraftPlayerSlotView({
  slot,
  hero,
  assignedPosition,
  effectiveRole,
  isPositionTentative,
  onQueryChange,
  onDismissSearchResults,
  onRoleChange,
  onSearch,
  onSelectPlayer,
  onChangePlayer,
  onOpenDetail,
  onOpenCounterPanel,
}: DraftPlayerSlotViewProps) {
  const playerSearchRef = useRef<HTMLDivElement>(null);
  const player = slot.selectedPlayer;
  const playerName = player?.personaname || `Player ${slot.position + 1}`;
  const canSearch = slot.query.trim().length > 0 && !slot.isSearching;

  function handleKeyDown(event: ReactKeyboardEvent<HTMLInputElement>) {
    if (event.key === "Enter" && canSearch) {
      void onSearch(slot.team, slot.position);
    }
  }

  function handleRoleSelectChange(value: string) {
    const nextRole = value === "auto" ? null : Number(value);
    onRoleChange(slot.team, slot.position, Number.isNaN(nextRole) ? null : nextRole);
  }

  const autoOptionLabel =
    slot.manualRole === null && effectiveRole !== null
      ? `Auto (P${effectiveRole})`
      : "Auto";

  useEffect(() => {
    if (slot.searchResults.length === 0) {
      return;
    }

    function closeSearchResultsOnOutsideClick(event: MouseEvent) {
      if (!playerSearchRef.current?.contains(event.target as Node)) {
        onDismissSearchResults(slot.team, slot.position);
      }
    }

    document.addEventListener("mousedown", closeSearchResultsOnOutsideClick);
    return () => {
      document.removeEventListener("mousedown", closeSearchResultsOnOutsideClick);
    };
  }, [
    onDismissSearchResults,
    slot.position,
    slot.searchResults.length,
    slot.team,
  ]);

  return (
    <div className={`bp-player-slot is-${slot.team}`}>
      <div className="bp-player-panel">
        {player ? (
          <div className="bp-selected-player">
            <div className="bp-selected-player-copy">
              <strong title={playerName}>
                {playerName}
              </strong>
              <div className="bp-selected-player-meta">
                <select
                  className="bp-player-role-select is-compact"
                  aria-label={`${playerName} position`}
                  value={slot.manualRole === null ? "auto" : String(slot.manualRole)}
                  onChange={(event) => handleRoleSelectChange(event.target.value)}
                >
                  <option value="auto">{autoOptionLabel}</option>
                  {[1, 2, 3, 4, 5].map((role) => (
                    <option key={role} value={String(role)}>
                      P{role}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <div className="bp-selected-player-actions">
              <button type="button" onClick={() => void onOpenDetail(player)}>
                Detail
              </button>
              <button
                type="button"
                onClick={() => void onChangePlayer(slot.team, slot.position)}
              >
                Change
              </button>
            </div>
          </div>
        ) : (
          <div className="bp-player-search" ref={playerSearchRef}>
            <div className="bp-player-search-row">
              <select
                className="bp-player-role-select"
                aria-label={`Player ${slot.position + 1} position`}
                value={slot.manualRole === null ? "auto" : String(slot.manualRole)}
                onChange={(event) => handleRoleSelectChange(event.target.value)}
              >
                <option value="auto">Auto</option>
                {[1, 2, 3, 4, 5].map((role) => (
                  <option key={role} value={String(role)}>
                    P{role}
                  </option>
                ))}
              </select>
              <input
                type="text"
                value={slot.query}
                placeholder={`Player ${slot.position + 1}`}
                onChange={(event) =>
                  onQueryChange(slot.team, slot.position, event.target.value)
                }
                onKeyDown={handleKeyDown}
              />
              <button
                type="button"
                disabled={!canSearch}
                onClick={() => void onSearch(slot.team, slot.position)}
              >
                {slot.isSearching ? "..." : "Find"}
              </button>
            </div>
            {slot.searchResults.length > 0 && (
              <div className="bp-player-results">
                {slot.searchResults.map((result) => (
                  <button
                    type="button"
                    key={result[0]}
                    onClick={() =>
                      void onSelectPlayer(slot.team, slot.position, result)
                    }
                  >
                    {result[1] ? <img src={result[1]} alt="" /> : <span />}
                    <strong>ID {result[0]}</strong>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
        {slot.isLoading && <span className="bp-player-message">Loading...</span>}
        {slot.error && <span className="bp-player-error">{slot.error}</span>}
      </div>

      <div className={`bp-player-avatar${player?.avatarfull ? " has-avatar" : ""}`}>
        {player?.avatarfull ? (
          <img src={player.avatarfull} alt={`${playerName} avatar`} />
        ) : (
          <span>Avatar</span>
        )}
      </div>

      <button
        className={`bp-lineup-hero${hero ? " has-hero" : ""}${!hero && effectiveRole !== null ? " has-reserved-role" : ""}`}
        type="button"
        disabled={!hero}
        title={
          hero
            ? `${assignedPosition ? `${isPositionTentative ? "Tentative " : ""}Pos ${assignedPosition} · ` : ""}Open Counter Panel for ${hero.localizedName}`
            : effectiveRole !== null
              ? `Waiting for ${slot.manualRole !== null ? "" : "Auto "}Pos ${effectiveRole} pick`
              : undefined
        }
        onClick={() => {
          if (hero) {
            void onOpenCounterPanel(hero);
          }
        }}
      >
        {hero ? (
          <>
            <img
              src={`https://cdn.cloudflare.steamstatic.com${hero.img}`}
              alt=""
              loading="lazy"
            />
            {assignedPosition && (
              <span
                className={`bp-lineup-hero-pos${isPositionTentative ? " is-tentative" : " is-final"}`}
              >
                {isPositionTentative ? `~P${assignedPosition}` : `P${assignedPosition}`}
              </span>
            )}
            <span className="bp-lineup-hero-name">{hero.localizedName}</span>
          </>
        ) : (
          <span>
            {effectiveRole !== null
              ? slot.manualRole !== null
                ? `Pos ${effectiveRole}`
                : `~Pos ${effectiveRole}`
              : `Pick ${slot.position + 1}`}
          </span>
        )}
      </button>
    </div>
  );
}

type TeamPanelProps = {
  team: Team;
  slots: DraftPlayerSlot[];
  lineup: number[];
  assignedPositions: (number | null)[];
  bans: number[];
  heroById: Map<number, HeroInfo>;
  playerCallbacks: Omit<
    DraftPlayerSlotViewProps,
    "slot" | "hero" | "assignedPosition" | "effectiveRole" | "isPositionTentative"
  >;
};

function TeamPanel({
  team,
  slots,
  lineup,
  assignedPositions,
  bans,
  heroById,
  playerCallbacks,
}: TeamPanelProps) {
  const isPositionTentative = lineup.length < 5;
  const resolvedRoles = useMemo(() => resolveTeamSlotRoles(slots), [slots]);
  const routedHeroes = useMemo(
    () => routeLineupToSlots(lineup, assignedPositions, resolvedRoles),
    [lineup, assignedPositions, resolvedRoles],
  );

  return (
    <section className={`bp-team-panel is-${team}`}>
      <header>
        <h2>{teamLabel(team)}</h2>
        <span>{lineup.length}/5 picks</span>
      </header>
      <div className="bp-team-slots">
        {slots.map((slot, slotIndex) => {
          const routed = routedHeroes[slotIndex];
          const hero = routed ? heroById.get(routed.heroId) : undefined;
          return (
            <DraftPlayerSlotView
              key={`${team}-${slot.position}`}
              slot={slot}
              hero={hero}
              assignedPosition={routed?.assignedPosition}
              effectiveRole={resolvedRoles[slotIndex] ?? null}
              isPositionTentative={isPositionTentative}
              {...playerCallbacks}
            />
          );
        })}
      </div>
      <div className="bp-ban-section">
        <span className="bp-ban-label">Bans</span>
        <div className="bp-ban-row">
          {Array.from({ length: 7 }, (_, index) => {
            const hero = heroById.get(bans[index]);
            return (
              <div
                className={`bp-ban-slot${hero ? " has-hero" : ""}`}
                key={`${team}-ban-${index}`}
                title={hero?.localizedName}
              >
                {hero ? (
                  <>
                    <img
                      src={`https://cdn.cloudflare.steamstatic.com${hero.img}`}
                      alt=""
                      loading="lazy"
                    />
                    <span className="bp-ban-name">{hero.localizedName}</span>
                  </>
                ) : (
                  index + 1
                )}
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}

function BpDraft() {
  const rankMenuRef = useRef<HTMLDivElement>(null);
  const sequenceMenuRef = useRef<HTMLDivElement>(null);
  const standardSequenceRef = useRef<DraftOperation[] | null>(null);
  const poolQueueRef = useRef<Promise<void>>(Promise.resolve());
  const requestVersionRef = useRef(0);
  const searchIterationsRef = useRef(DEFAULT_SEARCH_ITERATIONS);
  const skipNextBlurCommitRef = useRef(false);
  const [iterationsInput, setIterationsInput] = useState(
    String(DEFAULT_SEARCH_ITERATIONS),
  );
  const [rankBucket, setRankBucket] =
    useState<RankBucket>(DEFAULT_RANK_BUCKET);
  const [rankMenuOpen, setRankMenuOpen] = useState(false);
  const [sequenceMenuOpen, setSequenceMenuOpen] = useState(false);
  const [sequencePreset, setSequencePreset] =
    useState<SequencePreset>("default");
  const [heroes, setHeroes] = useState<HeroInfo[]>([]);
  const [draft, setDraft] = useState<DraftStatus | null>(null);
  const [evaluation, setEvaluation] = useState<DraftEvaluation | null>(null);
  const [report, setReport] = useState<MctsReport | null>(null);
  const [showAllRecommendations, setShowAllRecommendations] = useState(false);
  const [pendingHeroId, setPendingHeroId] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [radiantPlayers, setRadiantPlayers] = useState(() =>
    createPlayerSlots("radiant"),
  );
  const [direPlayers, setDirePlayers] = useState(() =>
    createPlayerSlots("dire"),
  );
  const radiantPlayersRef = useRef(radiantPlayers);
  const direPlayersRef = useRef(direPlayers);
  const [isSearchingDraft, setIsSearchingDraft] = useState(false);
  const [isApplying, setIsApplying] = useState(false);
  const [counterPanelEnabled, setCounterPanelEnabled] = useState(false);
  const [databaseDialogOpen, setDatabaseDialogOpen] = useState(false);
  const [error, setError] = useState("");

  const heroById = useMemo(
    () => new Map(heroes.map((hero) => [hero.heroId, hero])),
    [heroes],
  );
  const unavailableHeroIds = useMemo(
    () =>
      new Set([
        ...(draft?.radiant ?? []),
        ...(draft?.dire ?? []),
        ...(draft?.radiantBans ?? []),
        ...(draft?.direBans ?? []),
      ]),
    [draft],
  );
  const completedHeroIdsByStep = useMemo(() => {
    if (!draft) {
      return [] as Array<number | undefined>;
    }

    let radiantPickIndex = 0;
    let direPickIndex = 0;
    let radiantBanIndex = 0;
    let direBanIndex = 0;

    return draft.sequence.map((operation, index) => {
      if (index >= draft.step) {
        return undefined;
      }

      if (operation.action === "pick") {
        if (operation.team === "radiant") {
          return draft.radiant[radiantPickIndex++];
        }
        return draft.dire[direPickIndex++];
      }

      if (operation.team === "radiant") {
        return draft.radiantBans[radiantBanIndex++];
      }
      return draft.direBans[direBanIndex++];
    });
  }, [draft]);
  const filteredHeroes = useMemo(() => {
    const prefix = query.trim().toLocaleLowerCase();
    return prefix
      ? heroes.filter((hero) =>
          hero.localizedName.toLocaleLowerCase().startsWith(prefix),
        )
      : heroes;
  }, [heroes, query]);
  const pendingHero =
    pendingHeroId === null ? undefined : heroById.get(pendingHeroId);
  const lastStepOperation =
    draft && draft.step > 0 ? draft.sequence[draft.step - 1] : undefined;
  const lastStepHeroId =
    draft && draft.step > 0 ? completedHeroIdsByStep[draft.step - 1] : undefined;
  const lastStepHero =
    lastStepHeroId === undefined ? undefined : heroById.get(lastStepHeroId);
  const undoTitle = lastStepOperation
    ? `Undo ${teamLabel(lastStepOperation.team)} ${actionLabel(lastStepOperation.action)}${lastStepHero ? `: ${lastStepHero.localizedName}` : ""}`
    : "Nothing to undo";
  const visitedChoices = useMemo(
    () => (report?.choices ?? []).filter((choice) => choice.visits > 0),
    [report],
  );
  const visibleChoices = useMemo(
    () =>
      showAllRecommendations
        ? visitedChoices
        : visitedChoices.slice(0, DEFAULT_VISIBLE_RECOMMENDATIONS),
    [visitedChoices, showAllRecommendations],
  );

  useEffect(() => {
    let active = true;
    const createOperation = createBpPool(DEFAULT_RANK_BUCKET);
    poolQueueRef.current = createOperation;

    void Promise.all([
      createOperation,
      invoke<HeroInfo[]>("get_all_hero_info"),
    ])
      .then(([, loadedHeroes]) => {
        if (!active) {
          return;
        }
        setHeroes(loadedHeroes);
        return refreshDraft();
      })
      .catch((caughtError) => {
        if (active) {
          setError(getErrorMessage(caughtError));
        }
      });

    return () => {
      active = false;
      requestVersionRef.current += 1;
      void releaseBpPool(poolQueueRef.current).catch((caughtError) => {
        console.error("Failed to release BP draft:", caughtError);
      });
      void WebviewWindow.getByLabel(COUNTER_PANEL_LABEL)
        .then((panel) => panel?.close())
        .catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    if (!rankMenuOpen) {
      return;
    }

    function closeMenu(event: MouseEvent) {
      if (!rankMenuRef.current?.contains(event.target as Node)) {
        setRankMenuOpen(false);
      }
    }

    document.addEventListener("mousedown", closeMenu);
    return () => document.removeEventListener("mousedown", closeMenu);
  }, [rankMenuOpen]);

  useEffect(() => {
    if (!sequenceMenuOpen) {
      return;
    }

    function closeMenu(event: MouseEvent) {
      if (!sequenceMenuRef.current?.contains(event.target as Node)) {
        setSequenceMenuOpen(false);
      }
    }

    document.addEventListener("mousedown", closeMenu);
    return () => document.removeEventListener("mousedown", closeMenu);
  }, [sequenceMenuOpen]);

  async function refreshDraft(iterationsOverride?: number) {
    const requestVersion = ++requestVersionRef.current;
    const iterations = iterationsOverride ?? searchIterationsRef.current;
    setIsSearchingDraft(true);
    setError("");

    try {
      await poolQueueRef.current;
      const [nextDraft, nextEvaluation] = await Promise.all([
        invoke<DraftStatus>("get_bp_confrontation_state"),
        invoke<DraftEvaluation>("evaluate_bp_confrontation", {
          valueScale: SEARCH_CONFIG.valueScale,
        }),
      ]);
      if (requestVersion !== requestVersionRef.current) {
        return;
      }
      if (!standardSequenceRef.current) {
        standardSequenceRef.current = nextDraft.sequence.map((operation) => ({
          ...operation,
        }));
      }
      setDraft(nextDraft);
      setEvaluation(nextEvaluation);
      setShowAllRecommendations(false);

      if (nextDraft.complete) {
        setReport(null);
        return;
      }

      const nextReport = await invoke<MctsReport>("search_bp_confrontation", {
        ...SEARCH_CONFIG,
        iterations,
      });
      if (requestVersion === requestVersionRef.current) {
        setReport(nextReport);
      }
    } catch (caughtError) {
      if (requestVersion === requestVersionRef.current) {
        setError(getErrorMessage(caughtError));
        setReport(null);
      }
    } finally {
      if (requestVersion === requestVersionRef.current) {
        setIsSearchingDraft(false);
      }
    }
  }

  function commitIterationsInput() {
    const nextIterations = clampSearchIterations(iterationsInput);
    if (nextIterations === null) {
      setIterationsInput(String(searchIterationsRef.current));
      return;
    }

    const formatted = String(nextIterations);
    if (iterationsInput !== formatted) {
      setIterationsInput(formatted);
    }
    if (nextIterations === searchIterationsRef.current) {
      return;
    }

    searchIterationsRef.current = nextIterations;
    if (draft && !draft.complete) {
      void refreshDraft(nextIterations);
    }
  }

  function handleIterationsBlur() {
    if (skipNextBlurCommitRef.current) {
      skipNextBlurCommitRef.current = false;
      return;
    }
    commitIterationsInput();
  }

  function handleIterationsKeyDown(event: ReactKeyboardEvent<HTMLInputElement>) {
    if (event.key === "Enter") {
      event.preventDefault();
      commitIterationsInput();
      event.currentTarget.blur();
    } else if (event.key === "Escape") {
      event.preventDefault();
      skipNextBlurCommitRef.current = true;
      setIterationsInput(String(searchIterationsRef.current));
      event.currentTarget.blur();
    }
  }

  async function resetDraft(nextRankBucket: RankBucket) {
    requestVersionRef.current += 1;
    setRankBucket(nextRankBucket);
    setPendingHeroId(null);
    setReport(null);
    setPlayerSlots("radiant", () => createPlayerSlots("radiant"));
    setPlayerSlots("dire", () => createPlayerSlots("dire"));

    const operation = poolQueueRef.current
      .catch(() => undefined)
      .then(() =>
        invoke<void>("reset_bp_pool", { rankBucket: nextRankBucket }),
      );
    poolQueueRef.current = operation;

    try {
      await operation;
      await refreshDraft();
    } catch (caughtError) {
      setError(getErrorMessage(caughtError));
    }
  }

  function toggleRankBucket(index: number) {
    const next = [...rankBucket] as RankBucket;
    next[index] = !next[index];
    void resetDraft(next);
  }

  async function changeSequencePreset(nextPreset: SequencePreset) {
    const standardSequence = standardSequenceRef.current;
    if (!standardSequence) {
      setError("The default BP sequence is not loaded yet.");
      return;
    }

    setSequenceMenuOpen(false);
    setPendingHeroId(null);
    setReport(null);
    requestVersionRef.current += 1;

    const hadDraftProgress = (draft?.step ?? 0) > 0;
    if (hadDraftProgress) {
      setPlayerSlots("radiant", () => createPlayerSlots("radiant"));
      setPlayerSlots("dire", () => createPlayerSlots("dire"));
    }

    const operations = standardSequence.map((operation) => ({
      ...operation,
      team:
        nextPreset === "dire-first"
          ? operation.team === "radiant"
            ? ("dire" as const)
            : ("radiant" as const)
          : operation.team,
    }));

    const operation = poolQueueRef.current
      .catch(() => undefined)
      .then(async () => {
        if (hadDraftProgress) {
          await invoke<void>("reset_bp_pool", { rankBucket });
        }

        return invoke<DraftStatus>("set_bp_confrontation_sequence", {
          operations,
        });
      })
      .then((nextDraft) => {
        setDraft(nextDraft);
      });
    poolQueueRef.current = operation.then(() => undefined);

    try {
      await operation;
      setSequencePreset(nextPreset);
      await refreshDraft();
    } catch (caughtError) {
      setError(getErrorMessage(caughtError));
    }
  }

  async function confirmPendingChoice() {
    if (pendingHeroId === null || !draft || draft.complete) {
      return;
    }

    setIsApplying(true);
    setError("");
    const heroId = pendingHeroId;
    const operation = poolQueueRef.current
      .catch(() => undefined)
      .then(() =>
        invoke<DraftStatus>("apply_bp_confrontation_choice", { heroId }),
      )
      .then((nextDraft) => {
        setDraft(nextDraft);
      });
    poolQueueRef.current = operation.then(() => undefined);

    try {
      await operation;
      setPendingHeroId(null);
      await refreshDraft();
    } catch (caughtError) {
      setError(getErrorMessage(caughtError));
    } finally {
      setIsApplying(false);
    }
  }

  async function undoLastChoice() {
    if (!draft || draft.step === 0 || isApplying) {
      return;
    }

    requestVersionRef.current += 1;
    setIsApplying(true);
    setError("");
    setPendingHeroId(null);

    const operation = poolQueueRef.current
      .catch(() => undefined)
      .then(() => invoke<DraftStatus>("undo_bp_confrontation_choice"))
      .then((nextDraft) => {
        setDraft(nextDraft);
      });
    poolQueueRef.current = operation.then(() => undefined);

    try {
      await operation;
      void refreshDraft();
    } catch (caughtError) {
      setError(getErrorMessage(caughtError));
    } finally {
      setIsApplying(false);
    }
  }

  function setPlayerSlots(team: Team, updater: (slots: DraftPlayerSlot[]) => DraftPlayerSlot[]) {
    if (team === "radiant") {
      const next = updater(radiantPlayersRef.current);
      radiantPlayersRef.current = next;
      setRadiantPlayers(next);
    } else {
      const next = updater(direPlayersRef.current);
      direPlayersRef.current = next;
      setDirePlayers(next);
    }
  }

  function updatePlayerSlot(
    team: Team,
    position: number,
    updater: (slot: DraftPlayerSlot) => DraftPlayerSlot,
  ) {
    setPlayerSlots(team, (slots) =>
      slots.map((slot) => (slot.position === position ? updater(slot) : slot)),
    );
  }

  async function changePlayerRole(team: Team, position: number, nextRole: number | null) {
    let nextSlots: DraftPlayerSlot[] = [];
    setPlayerSlots(team, (slots) => {
      nextSlots = applyManualRoleChange(slots, position, nextRole);
      return nextSlots;
    });

    if (!nextSlots.some((slot) => slot.selectedPlayer !== null)) {
      return;
    }

    const roles = nextSlots.map((slot) => slot.manualRole);
    const operation = poolQueueRef.current
      .catch(() => undefined)
      .then(() =>
        invoke<void>("set_bp_pool_player_roles", { team, roles }),
      );
    poolQueueRef.current = operation;

    try {
      await operation;
      await refreshDraft();
    } catch (caughtError) {
      setError(getErrorMessage(caughtError));
    }
  }

  function changePlayerQuery(team: Team, position: number, nextQuery: string) {
    updatePlayerSlot(team, position, (slot) => ({
      ...slot,
      query: nextQuery,
      searchResults: [],
      error: "",
    }));
  }

  function dismissPlayerSearchResults(team: Team, position: number) {
    updatePlayerSlot(team, position, (slot) => ({
      ...slot,
      searchResults: [],
    }));
  }

  async function searchPlayer(team: Team, position: number) {
    const slots = team === "radiant" ? radiantPlayers : direPlayers;
    const queryValue = slots[position]?.query.trim();
    if (!queryValue) {
      return;
    }

    updatePlayerSlot(team, position, (slot) => ({
      ...slot,
      isSearching: true,
      searchResults: [],
      error: "",
    }));

    try {
      const results = await invoke<PlayerSearchResult[]>("search_personname", {
        name: queryValue,
      });
      updatePlayerSlot(team, position, (slot) => ({
        ...slot,
        isSearching: false,
        searchResults: results,
        error: results.length === 0 ? "No players found." : "",
      }));
    } catch (caughtError) {
      updatePlayerSlot(team, position, (slot) => ({
        ...slot,
        isSearching: false,
        error: getErrorMessage(caughtError),
      }));
    }
  }

  async function selectPlayer(
    team: Team,
    position: number,
    result: PlayerSearchResult,
  ) {
    const [accountId, searchAvatar] = result;
    updatePlayerSlot(team, position, (slot) => ({
      ...slot,
      isLoading: true,
      searchResults: [],
      error: "",
    }));

    try {
      const [player, heroPool] = await Promise.all([
        invoke<PlayerProfile>("serch_player", { id: accountId }),
        invoke<HeroPoolItem[]>("search_hero_pool", { id: accountId }),
      ]);
      const selectedPlayer: PlayerProfile = {
        rank_tier: player.rank_tier ?? null,
        account_id: player.account_id ?? accountId,
        personaname: player.personaname ?? `Player ${accountId}`,
        avatarfull: player.avatarfull || searchAvatar || null,
      };
      const latestSlots =
        team === "radiant"
          ? radiantPlayersRef.current
          : direPlayersRef.current;
      const latestManualRole = latestSlots[position]?.manualRole ?? null;
      const operation = poolQueueRef.current
        .catch(() => undefined)
        .then(() =>
          invoke<void>("add_bp_pool_player", {
            accountId: selectedPlayer.account_id,
            heroPool,
            team,
            slotIndex: position,
            manualRole: latestManualRole,
          }),
        );
      poolQueueRef.current = operation;
      const [inference] = await Promise.all([
        invoke<PlayerPositionInference>("infer_bp_player_position", { heroPool }),
        operation,
      ]);

      updatePlayerSlot(team, position, (slot) => ({
        ...slot,
        query: "",
        selectedPlayer,
        preferredPositions:
          inference.preferredPosition !== null ? inference.probabilities : null,
        isLoading: false,
        error: "",
      }));
      await refreshDraft();
    } catch (caughtError) {
      updatePlayerSlot(team, position, (slot) => ({
        ...slot,
        isLoading: false,
        error: getErrorMessage(caughtError),
      }));
    }
  }

  async function changePlayer(team: Team, position: number) {
    const slots = team === "radiant" ? radiantPlayers : direPlayers;
    const accountId = slots[position]?.selectedPlayer?.account_id;
    const clearKeepingManualRole = (slot: DraftPlayerSlot): DraftPlayerSlot => ({
      ...createPlayerSlots(team)[position],
      manualRole: slot.manualRole,
    });
    if (!accountId) {
      updatePlayerSlot(team, position, clearKeepingManualRole);
      return;
    }

    try {
      const operation = poolQueueRef.current
        .catch(() => undefined)
        .then(() =>
          invoke<void>("remove_bp_pool_player", {
            accountId,
            team,
            slotIndex: position,
          }),
        );
      poolQueueRef.current = operation;
      await operation;
      updatePlayerSlot(team, position, clearKeepingManualRole);
      await refreshDraft();
    } catch (caughtError) {
      updatePlayerSlot(team, position, (slot) => ({
        ...slot,
        error: getErrorMessage(caughtError),
      }));
    }
  }

  async function openPlayerDetail(player: PlayerProfile) {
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

    const playerName = encodeURIComponent(
      player.personaname ?? `Player ${accountId}`,
    );
    const detailWindow = new WebviewWindow(label, {
      url: `/?view=player-detail&playerId=${accountId}&playerName=${playerName}`,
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
      setError(`Failed to open Player Detail: ${String(event.payload)}`);
    });
  }

  async function openCounterPanel(hero: HeroInfo) {
    if (!counterPanelEnabled) {
      return;
    }

    const payload: CounterPanelPayload = {
      heroId: hero.heroId,
      heroName: hero.localizedName,
      rankBucket,
    };
    let panelPosition: { x: number; y: number } | undefined;

    try {
      const currentWindow = getCurrentWindow();
      const [mainPosition, mainSize, scaleFactor] = await Promise.all([
        currentWindow.outerPosition(),
        currentWindow.outerSize(),
        currentWindow.scaleFactor(),
      ]);
      panelPosition = {
        x: (mainPosition.x + mainSize.width + 8) / scaleFactor,
        y: mainPosition.y / scaleFactor,
      };
    } catch {
      panelPosition = undefined;
    }

    const existingPanel = await WebviewWindow.getByLabel(COUNTER_PANEL_LABEL);
    if (existingPanel) {
      if (panelPosition) {
        await existingPanel.setPosition(
          new LogicalPosition(panelPosition.x, panelPosition.y),
        );
      }
      await existingPanel.show();
      await emitTo(COUNTER_PANEL_LABEL, COUNTER_PANEL_UPDATED_EVENT, payload);
      return;
    }

    const panelParams = new URLSearchParams({
      view: "counter-panel",
      heroId: String(payload.heroId),
      heroName: payload.heroName,
      rankBucket: payload.rankBucket
        .map((selected) => (selected ? "1" : "0"))
        .join(""),
    });
    const panel = new WebviewWindow(COUNTER_PANEL_LABEL, {
      url: `/?${panelParams.toString()}`,
      title: "Counter Analysis",
      width: 470,
      height: 720,
      minWidth: 380,
      minHeight: 500,
      ...(panelPosition ?? { center: true }),
      resizable: true,
      focus: false,
    });

    panel.once("tauri://error", (event) => {
      setError(`Failed to open Counter Panel: ${String(event.payload)}`);
    });
  }

  async function toggleCounterPanel() {
    const nextEnabled = !counterPanelEnabled;
    setCounterPanelEnabled(nextEnabled);

    if (!nextEnabled) {
      try {
        const panel = await WebviewWindow.getByLabel(COUNTER_PANEL_LABEL);
        await panel?.close();
      } catch {
        // The panel may already be closed.
      }
    }
  }

  const playerCallbacks = {
    onQueryChange: changePlayerQuery,
    onDismissSearchResults: dismissPlayerSearchResults,
    onRoleChange: changePlayerRole,
    onSearch: searchPlayer,
    onSelectPlayer: selectPlayer,
    onChangePlayer: changePlayer,
    onOpenDetail: openPlayerDetail,
    onOpenCounterPanel: openCounterPanel,
  };

  return (
    <main className="bp-draft-page">
      <header className="bp-draft-toolbar">
        <button type="button" onClick={() => setDatabaseDialogOpen(true)}>
          Database
        </button>
        <div className="bp-draft-title">
          <h1>BP Draft</h1>
          <span>24-step decision workspace</span>
        </div>
        <div className="bp-draft-toolbar-actions">
          <div className="bp-counter-panel-toggle">
            <span>Counter Panel</span>
            <button
              className={counterPanelEnabled ? "is-enabled" : ""}
              type="button"
              role="switch"
              aria-label="Toggle Counter Panel"
              aria-checked={counterPanelEnabled}
              onClick={() => void toggleCounterPanel()}
            >
              <span />
            </button>
          </div>
          <div className="bp-draft-sequence" ref={sequenceMenuRef}>
            <button
              type="button"
              disabled={!draft || isApplying}
              aria-expanded={sequenceMenuOpen}
              onClick={() => {
                setRankMenuOpen(false);
                setSequenceMenuOpen((open) => !open);
              }}
            >
              BP Sequence
            </button>
            {sequenceMenuOpen && (
              <div className="bp-draft-sequence-menu">
                <button
                  className={sequencePreset === "default" ? "is-active" : ""}
                  type="button"
                  onClick={() => void changeSequencePreset("default")}
                >
                  <strong>Radiant First</strong>
                  <span>Radiant acts first</span>
                </button>
                <button
                  className={sequencePreset === "dire-first" ? "is-active" : ""}
                  type="button"
                  onClick={() => void changeSequencePreset("dire-first")}
                >
                  <strong>Dire First</strong>
                  <span>Swap Radiant and Dire</span>
                </button>
              </div>
            )}
          </div>
          <div className="bp-draft-rank" ref={rankMenuRef}>
            <button
              type="button"
              aria-expanded={rankMenuOpen}
              onClick={() => {
                setSequenceMenuOpen(false);
                setRankMenuOpen((open) => !open);
              }}
            >
              Rank Bucket
            </button>
            {rankMenuOpen && (
              <div className="bp-draft-rank-menu">
                {rankBucket.map((checked, index) => (
                  <label key={index + 1}>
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
          <button type="button" onClick={() => void resetDraft(rankBucket)}>
            Clear
          </button>
        </div>
      </header>

      {databaseDialogOpen && (
        <Database onClose={() => setDatabaseDialogOpen(false)} />
      )}

      <div className="bp-draft-layout">
        <TeamPanel
          team="radiant"
          slots={radiantPlayers}
          lineup={draft?.radiant ?? []}
          assignedPositions={draft?.radiantPositions ?? []}
          bans={draft?.radiantBans ?? []}
          heroById={heroById}
          playerCallbacks={playerCallbacks}
        />

        <section className="bp-draft-center">
          <div className={`bp-current-action is-${draft?.currentTeam ?? "complete"}`}>
            <span>
              Step {Math.min((draft?.step ?? 0) + 1, draft?.totalSteps ?? 24)} /{" "}
              {draft?.totalSteps ?? 24}
            </span>
            <strong>
              {draft?.complete
                ? "Draft Complete"
                : `${teamLabel(draft?.currentTeam ?? null)} ${actionLabel(draft?.currentAction ?? null)}`}
            </strong>
            <small>
              {isSearchingDraft ? "Calculating recommendations..." : "Choose any legal hero"}
            </small>
          </div>

          <div className="bp-timeline" aria-label="24-step draft timeline">
            {(draft?.sequence ?? []).map((operation, index) => {
              const heroId = completedHeroIdsByStep[index];
              const timelineHero =
                heroId === undefined ? undefined : heroById.get(heroId);
              const heroName = timelineHero?.localizedName;
              const actionTitle = `${index + 1}. ${teamLabel(operation.team)} ${actionLabel(operation.action)}`;

              return (
                <div
                  className={`bp-timeline-step is-${operation.team} is-${operation.action}${index < (draft?.step ?? 0) ? " is-done" : ""}${index === draft?.step ? " is-current" : ""}${timelineHero ? " has-hero" : ""}`}
                  key={index}
                  title={heroName ? `${actionTitle}: ${heroName}` : actionTitle}
                >
                  {timelineHero && (
                    <img
                      src={`https://cdn.cloudflare.steamstatic.com${timelineHero.img}`}
                      alt=""
                      loading="lazy"
                    />
                  )}
                  <span>{index + 1}</span>
                  <strong>{operation.team === "radiant" ? "R" : "D"}</strong>
                  <small>{operation.action === "pick" ? "P" : "B"}</small>
                </div>
              );
            })}
          </div>

          {evaluation && (
            <section
              className={`bp-evaluation${draft?.complete ? " is-complete" : ""}`}
              aria-label="Lineup evaluation"
            >
              <header className="bp-evaluation-header">
                <h2>
                  {draft?.complete
                    ? "Final Lineup Evaluation"
                    : "Live Lineup Evaluation"}
                </h2>
                <div className="bp-evaluation-summary">
                  <span
                    className={`bp-evaluation-verdict${
                      evaluation.advantage > 0.002
                        ? " is-radiant"
                        : evaluation.advantage < -0.002
                          ? " is-dire"
                          : ""
                    }`}
                  >
                    {Math.abs(evaluation.advantage) <= 0.002
                      ? "Even Matchup"
                      : evaluation.advantage > 0
                        ? `Radiant ${(evaluation.radiantWinProbability * 100).toFixed(1)}%`
                        : `Dire ${((1 - evaluation.radiantWinProbability) * 100).toFixed(1)}%`}
                  </span>
                  <span className="bp-evaluation-diff">
                    Adv {formatSigned(evaluation.advantage)}
                  </span>
                </div>
              </header>

              <div className="bp-evaluation-bar-wrap">
                <span className="is-radiant">
                  {(evaluation.radiantWinProbability * 100).toFixed(1)}%
                </span>
                <div className="bp-evaluation-bar" role="img" aria-label="Win probability balance">
                  <div
                    className="bp-evaluation-bar-radiant"
                    style={{
                      width: `${(evaluation.radiantWinProbability * 100).toFixed(1)}%`,
                    }}
                  />
                </div>
                <span className="is-dire">
                  {((1 - evaluation.radiantWinProbability) * 100).toFixed(1)}%
                </span>
              </div>

              <div className="bp-evaluation-teams">
                {(
                  [
                    ["Radiant", "radiant", evaluation.radiant],
                    ["Dire", "dire", evaluation.dire],
                  ] as const
                ).map(([label, teamKey, teamEval]) => (
                  <div className={`bp-evaluation-team is-${teamKey}`} key={teamKey}>
                    <div className="bp-evaluation-team-head">
                      <strong>{label}</strong>
                      <span>Total {formatSigned(teamEval.totalScore)}</span>
                    </div>
                    <div className="bp-evaluation-metrics">
                      <span>Base {formatSigned(teamEval.heroStrengthUtility)}</span>
                      <span>vs {formatSigned(teamEval.counterUtility)}</span>
                      <span>with {formatSigned(teamEval.synergyUtility)}</span>
                      {Math.abs(teamEval.playerUtility) > 1e-6 && (
                        <span>Player {formatSigned(teamEval.playerUtility)}</span>
                      )}
                      <span>
                        Pos {(teamEval.positionFitScore * 100).toFixed(0)}% (
                        {formatSigned(teamEval.positionScore)})
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            </section>
          )}

          {pendingHero && draft && !draft.complete && (
            <div className={`bp-confirm-action is-${draft.currentTeam}`}>
              <div>
                <span>Pending action</span>
                <strong>
                  {teamLabel(draft.currentTeam)} {actionLabel(draft.currentAction)}{" "}
                  {pendingHero.localizedName}
                </strong>
              </div>
              <div>
                <button type="button" onClick={() => setPendingHeroId(null)}>
                  Cancel
                </button>
                <button
                  className="is-primary"
                  type="button"
                  disabled={isApplying}
                  onClick={() => void confirmPendingChoice()}
                >
                  {isApplying ? "Applying..." : `Confirm ${actionLabel(draft.currentAction)}`}
                </button>
              </div>
            </div>
          )}

          {error && <p className="bp-draft-error">{error}</p>}

          <section className="bp-recommendations">
            <header>
              <div className="bp-recommendations-heading">
                <h2>Search Recommendations</h2>
                <button
                  className="bp-recommendations-undo"
                  type="button"
                  disabled={!draft || draft.step === 0 || isApplying}
                  title={undoTitle}
                  onClick={() => void undoLastChoice()}
                >
                  <span className="bp-recommendations-undo-icon" aria-hidden="true">
                    ↶
                  </span>
                  Undo
                </button>
              </div>
              <div className="bp-recommendations-meta">
                <label
                  className="bp-recommendations-iterations"
                  title={`MCTS iterations per step (${MIN_SEARCH_ITERATIONS.toLocaleString()}–${MAX_SEARCH_ITERATIONS.toLocaleString()}, press Enter or blur to apply)`}
                >
                  <input
                    type="text"
                    inputMode="numeric"
                    aria-label="MCTS iterations"
                    value={iterationsInput}
                    disabled={isApplying}
                    onChange={(event) =>
                      setIterationsInput(event.target.value.replace(/[^\d]/g, ""))
                    }
                    onBlur={handleIterationsBlur}
                    onKeyDown={handleIterationsKeyDown}
                  />
                  <span>iterations</span>
                </label>
                {report && (
                  <span>· {report.nodes.toLocaleString()} nodes</span>
                )}
                {visitedChoices.length > DEFAULT_VISIBLE_RECOMMENDATIONS && (
                  <button
                    className="bp-recommendations-toggle"
                    type="button"
                    onClick={() =>
                      setShowAllRecommendations((current) => !current)
                    }
                  >
                    {showAllRecommendations
                      ? `Top ${DEFAULT_VISIBLE_RECOMMENDATIONS}`
                      : `Show all (${visitedChoices.length})`}
                  </button>
                )}
              </div>
            </header>
            <div className="bp-recommendation-grid">
              {visibleChoices.map((choice, index) => {
                const hero = heroById.get(choice.heroId);
                if (!hero) {
                  return null;
                }
                return (
                  <button
                    className="bp-recommendation-image-button"
                    type="button"
                    key={choice.heroId}
                    disabled={isApplying || draft?.complete}
                    title={`${hero.localizedName} | Q ${formatSigned(choice.meanValue)} | Utility ${formatSigned(choice.localUtility)} (Base ${formatSigned(choice.baseUtility)}, Pos ${formatSigned(choice.positionAdjustment)}) | ${choice.visits.toLocaleString()} visits`}
                    onClick={() => {
                      setPendingHeroId(choice.heroId);
                      void openCounterPanel(hero);
                    }}
                  >
                    <img
                      src={`https://cdn.cloudflare.steamstatic.com${hero.img}`}
                      alt=""
                      loading="lazy"
                    />
                    <span className="bp-recommendation-rank">
                      #{index + 1}
                    </span>
                    <span className="bp-recommendation-visits">
                      {choice.visits.toLocaleString()}
                    </span>
                    <span
                      className={`bp-recommendation-value${
                        choice.meanValue >= 0 ? " is-positive" : " is-negative"
                      }`}
                    >
                      {formatSigned(choice.meanValue, 2)}
                    </span>
                    <span className="bp-recommendation-name">
                      {hero.localizedName}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>

          <section className="bp-hero-pool">
            <header>
              <h2>All Heroes</h2>
              <input
                type="search"
                value={query}
                placeholder="Search by prefix"
                onChange={(event) => setQuery(event.target.value)}
              />
            </header>
            <div className="bp-hero-grid">
              {filteredHeroes.map((hero) => {
                const unavailable = unavailableHeroIds.has(hero.heroId);
                return (
                  <button
                    className="bp-hero-image-button"
                    type="button"
                    key={hero.heroId}
                    disabled={unavailable || isApplying || draft?.complete}
                    title={hero.localizedName}
                    onClick={() => {
                      setPendingHeroId(hero.heroId);
                      void openCounterPanel(hero);
                    }}
                  >
                    <img
                      src={`https://cdn.cloudflare.steamstatic.com${hero.img}`}
                      alt=""
                      loading="lazy"
                    />
                    <span className="bp-hero-image-name">
                      {hero.localizedName}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>
        </section>

        <TeamPanel
          team="dire"
          slots={direPlayers}
          lineup={draft?.dire ?? []}
          assignedPositions={draft?.direPositions ?? []}
          bans={draft?.direBans ?? []}
          heroById={heroById}
          playerCallbacks={playerCallbacks}
        />
      </div>
    </main>
  );
}

export default BpDraft;
