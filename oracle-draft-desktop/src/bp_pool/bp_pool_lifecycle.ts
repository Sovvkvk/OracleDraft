import { invoke } from "@tauri-apps/api/core";

export type RankBucket = [
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
  boolean,
];

let lifecycleQueue: Promise<void> = Promise.resolve();

export function createBpPool(rankBucket: RankBucket) {
  const operation = lifecycleQueue
    .catch(() => undefined)
    .then(() => invoke<void>("create_bp_pool", { rankBucket }));
  lifecycleQueue = operation;
  return operation;
}

export function releaseBpPool(after: Promise<void>) {
  const operation = lifecycleQueue
    .catch(() => undefined)
    .then(() => after.catch(() => undefined))
    .then(() => invoke<void>("remove_bp_pool"));
  lifecycleQueue = operation;
  return operation;
}
