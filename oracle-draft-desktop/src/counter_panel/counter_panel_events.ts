export const COUNTER_PANEL_UPDATED_EVENT = "bp-counter-panel-updated";

export type CounterPanelRankBucket = [
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
];

export type CounterPanelPayload = {
  heroId: number;
  heroName: string;
  rankBucket: CounterPanelRankBucket;
};
