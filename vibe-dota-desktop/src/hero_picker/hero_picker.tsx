import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  HERO_SELECTED_EVENT,
  type HeroPickerOption,
  type HeroScore,
  type HeroSelectedPayload,
  type SelectedHero,
} from "./hero_picker_events";

const MAIN_WINDOW_LABEL = "main";
type PickerMode = "default" | "utility";

type PlayerPoolSelection = [boolean, boolean, boolean];

const PLAYER_POOL_OPTIONS = [
  { label: "self_pool", index: 0 },
  { label: "ally_pool", index: 1 },
  { label: "enemy_pool", index: 2 },
] as const;

function getErrorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function HeroPicker() {
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [heroes, setHeroes] = useState<SelectedHero[]>([]);
  const [sortedChoices, setSortedChoices] = useState<Array<[HeroScore, number]>>(
    [],
  );
  const [mode, setMode] = useState<PickerMode>("utility");
  const [poolSelection, setPoolSelection] =
    useState<PlayerPoolSelection>([true, true, true]);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("Loading heroes...");

  const params = new URLSearchParams(window.location.search);
  const slotNumber = Number(params.get("slotNumber"));
  const poolId = params.get("poolId") ?? "";
  const team = params.get("team") ?? "";
  const position = Number(params.get("position"));
  const playerId = Number(params.get("playerId"));

  useEffect(() => {
    searchInputRef.current?.focus();
  }, []);

  useEffect(() => {
    let isActive = true;

    if (!Number.isInteger(slotNumber) || slotNumber < 1 || slotNumber > 10) {
      setStatus("Invalid player slot.");
      return;
    }

    void invoke<SelectedHero[]>("get_all_hero_info")
      .then((heroInfo) => {
        if (isActive) {
          setHeroes(heroInfo);
          setStatus("");
        }
      })
      .catch((error) => {
        if (isActive) {
          setStatus(`Failed to load heroes: ${getErrorMessage(error)}`);
        }
      });

    return () => {
      isActive = false;
    };
  }, [slotNumber]);

  useEffect(() => {
    let isActive = true;

    if (mode !== "utility") {
      return;
    }

    if (
      !poolId ||
      (team !== "radiant" && team !== "dire") ||
      !Number.isInteger(position) ||
      position < 0 ||
      position > 4 ||
      !Number.isInteger(playerId) ||
      playerId < 0
    ) {
      setSortedChoices([]);
      setStatus("Invalid BP pool parameters.");
      return;
    }

    setStatus("Calculating utility order...");
    void invoke<Array<[HeroScore, number]>>("get_bp_pool_sorted_choices", {
      poolId,
      team,
      position,
      playerId,
      mode: poolSelection,
    })
      .then((choices) => {
        if (isActive) {
          setSortedChoices(choices);
          setStatus("");
        }
      })
      .catch((error) => {
        if (isActive) {
          setSortedChoices([]);
          setStatus(`Failed to rank heroes: ${getErrorMessage(error)}`);
        }
      });

    return () => {
      isActive = false;
    };
  }, [mode, playerId, poolId, position, poolSelection, team]);

  const options = useMemo<HeroPickerOption[]>(() => {
    if (mode === "default") {
      return heroes.map((hero) => ({
        hero,
        heroScore: null,
        utility: null,
      }));
    }

    const heroById = new Map(heroes.map((hero) => [hero.heroId, hero]));

    return sortedChoices.flatMap(([heroScore, utility]) => {
      const hero = heroById.get(heroScore.heroId);
      return hero ? [{ hero, heroScore, utility }] : [];
    });
  }, [heroes, mode, sortedChoices]);

  const filteredOptions = useMemo(() => {
    const prefix = query.trim().toLocaleLowerCase();

    if (!prefix) {
      return options;
    }

    return options.filter(({ hero }) =>
      hero.localizedName.toLocaleLowerCase().startsWith(prefix),
    );
  }, [options, query]);

  async function selectHero(option: HeroPickerOption) {
    const payload: HeroSelectedPayload = {
      slotNumber,
      hero: option.hero,
      ...(option.heroScore ? { heroScore: option.heroScore } : {}),
      ...(option.utility !== null ? { utility: option.utility } : {}),
    };

    try {
      await emitTo(MAIN_WINDOW_LABEL, HERO_SELECTED_EVENT, payload);
      await getCurrentWindow().close();
    } catch (error) {
      setStatus(`Failed to select hero: ${getErrorMessage(error)}`);
    }
  }

  function togglePoolSelection(index: 0 | 1 | 2) {
    setPoolSelection((current) => {
      const next = [...current] as PlayerPoolSelection;
      next[index] = !next[index];
      return next;
    });
  }

  return (
    <main className="hero-picker-page">
      <header className="hero-picker-header">
        <input
          ref={searchInputRef}
          className="hero-picker-search"
          type="search"
          value={query}
          placeholder="Search hero name"
          aria-label="Search hero name by prefix"
          onChange={(event) => setQuery(event.target.value)}
        />
        <span className="hero-picker-count">{filteredOptions.length} heroes</span>
        <div className="hero-picker-mode-control">
          <span
            className={`hero-picker-mode-label${mode === "default" ? " is-active" : ""}`}
          >
            Mode 1
          </span>
          <button
            className={`hero-picker-mode-switch${mode === "utility" ? " is-utility" : ""}`}
            type="button"
            role="switch"
            aria-label="Switch hero ordering mode"
            aria-checked={mode === "utility"}
            onClick={() =>
              setMode((current) =>
                current === "default" ? "utility" : "default",
              )
            }
          >
            <span className="hero-picker-mode-thumb" />
          </button>
          <span
            className={`hero-picker-mode-label${mode === "utility" ? " is-active" : ""}`}
          >
            Mode 2
          </span>
        </div>
        {mode === "utility" && (
          <div className="hero-picker-pool-control">
            {PLAYER_POOL_OPTIONS.map(({ label, index }) => (
                <label className="hero-picker-pool-option" key={label}>
                  <input
                    type="checkbox"
                    checked={poolSelection[index]}
                    onChange={() => togglePoolSelection(index)}
                  />
                  <span>{label}</span>
                </label>
            ))}
          </div>
        )}
      </header>

      {status && <p className="hero-picker-status">{status}</p>}

      {!status && filteredOptions.length === 0 && (
        <p className="hero-picker-status">No heroes start with "{query.trim()}".</p>
      )}

      <div className="hero-picker-grid">
        {filteredOptions.map((option) => (
          <button
            className="hero-picker-option"
            type="button"
            key={option.hero.heroId}
            title={`${option.hero.localizedName} | ${option.hero.primaryAttr} | ${option.hero.attackType}`}
            onClick={() => void selectHero(option)}
          >
            <span className="hero-picker-option-name">
              {option.hero.localizedName}
            </span>
            <span className="hero-picker-option-id">H{option.hero.heroId}</span>
          </button>
        ))}
      </div>
    </main>
  );
}

export default HeroPicker;
