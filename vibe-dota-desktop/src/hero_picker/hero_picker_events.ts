export const HERO_SELECTED_EVENT = "rank-hero-selected";

export type SelectedHero = {
  heroId: number;
  localizedName: string;
  primaryAttr: string;
  attackType: string;
};

export type HeroScore = {
  heroId: number;
  position: number;
  winrateGlobal: number;
  threatCounter: Array<[number, number]>;
};

export type HeroPickerOption = {
  hero: SelectedHero;
  heroScore: HeroScore | null;
  utility: number | null;
};

export type HeroSelectedPayload = {
  slotNumber: number;
  hero: SelectedHero;
  heroScore?: HeroScore;
  utility?: number;
};
