import {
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

function Rank({ onBack }: RankProps) {
  const inputBoxes = Array.from({ length: 10 }, (_, index) => index + 1);
  const playerColumns = [inputBoxes.slice(0, 5), inputBoxes.slice(5, 10)];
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
            {column.map((inputNumber) => (
              <div key={inputNumber} className="rank-player-slot">
                <input
                  className="rank-input"
                  type="text"
                  placeholder={`ID ${inputNumber}`}
                />
                <div
                  className="rank-avatar-slot"
                  aria-label={`player avatar ${inputNumber}`}
                >
                  Avatar
                </div>
              </div>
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
