export type PlayerRoleSlotInput = {
  position: number;
  manualRole: number | null;
  preferredPositions: number[] | null;
};

export type RoutedSlotHero = {
  heroId: number;
  assignedPosition: number;
};

const ROLE_OPTIONS = [1, 2, 3, 4, 5] as const;

/**
 * Updates `targetPosition`'s manual role lock while keeping manual locks unique
 * across the team by swapping with or releasing any conflicting slot.
 */
export function applyManualRoleChange<
  T extends { position: number; manualRole: number | null },
>(slots: readonly T[], targetPosition: number, nextRole: number | null): T[] {
  const targetSlot = slots.find((slot) => slot.position === targetPosition);
  if (!targetSlot || targetSlot.manualRole === nextRole) {
    return [...slots];
  }

  const previousTargetRole = targetSlot.manualRole;
  return slots.map((slot) => {
    if (slot.position === targetPosition) {
      return { ...slot, manualRole: nextRole };
    }
    if (nextRole !== null && slot.manualRole === nextRole) {
      return { ...slot, manualRole: previousTargetRole };
    }
    return slot;
  });
}

/**
 * Resolves a collision-free effective role (`1..=5` or `null`) for each slot on a team.
 *
 * Manual locks take precedence. Auto slots backed by an inferred player position
 * profile are assigned to remaining free roles to maximize combined tendency probability.
 */
export function resolveTeamSlotRoles(
  slots: readonly PlayerRoleSlotInput[],
): Array<number | null> {
  const resolved = slots.map((slot) => slot.manualRole);
  const takenRoles = new Set<number>();

  for (const role of resolved) {
    if (role !== null) {
      takenRoles.add(role);
    }
  }

  const autoIndices: number[] = [];
  slots.forEach((slot, index) => {
    if (slot.manualRole === null && slot.preferredPositions !== null) {
      autoIndices.push(index);
    }
  });

  if (autoIndices.length === 0) {
    return resolved;
  }

  const freeRoles = ROLE_OPTIONS.filter((role) => !takenRoles.has(role));
  if (freeRoles.length === 0) {
    return resolved;
  }

  let bestSum = Number.NEGATIVE_INFINITY;
  let bestAssignment: number[] = [];
  const currentAssignment: number[] = Array(autoIndices.length).fill(0);
  const usedMask = new Set<number>();

  function search(autoOffset: number, runningSum: number) {
    if (autoOffset === autoIndices.length || autoOffset === freeRoles.length) {
      if (runningSum > bestSum) {
        bestSum = runningSum;
        bestAssignment = [...currentAssignment];
      }
      return;
    }

    const slot = slots[autoIndices[autoOffset]];
    const profile = slot.preferredPositions;
    if (!profile) {
      return;
    }

    for (const role of freeRoles) {
      if (usedMask.has(role)) {
        continue;
      }
      usedMask.add(role);
      currentAssignment[autoOffset] = role;
      search(autoOffset + 1, runningSum + (profile[role - 1] ?? 0));
      usedMask.delete(role);
    }
  }

  search(0, 0);

  autoIndices.forEach((slotIndex, autoOffset) => {
    const assignedRole = bestAssignment[autoOffset];
    if (assignedRole && assignedRole >= 1 && assignedRole <= 5) {
      resolved[slotIndex] = assignedRole;
    }
  });

  return resolved;
}

/**
 * Maps picked heroes (with their current inferred `Pos1..Pos5` assignment) onto
 * the five team UI slots, prioritizing slots whose resolved player role matches
 * each hero's position and leaving unmatched role-reserved slots empty.
 */
export function routeLineupToSlots(
  lineup: readonly number[],
  assignedPositions: readonly (number | null)[],
  resolvedRoles: readonly (number | null)[],
): Array<RoutedSlotHero | undefined> {
  const routed: Array<RoutedSlotHero | undefined> = Array(resolvedRoles.length).fill(
    undefined,
  );
  const roleByHeroId = new Map<number, number>();

  assignedPositions.forEach((heroId, index) => {
    if (heroId !== null) {
      roleByHeroId.set(heroId, index + 1);
    }
  });

  const placedHeroIds = new Set<number>();

  resolvedRoles.forEach((role, slotIndex) => {
    if (role === null) {
      return;
    }
    const heroId = assignedPositions[role - 1];
    if (heroId !== null && heroId !== undefined && !placedHeroIds.has(heroId)) {
      routed[slotIndex] = { heroId, assignedPosition: role };
      placedHeroIds.add(heroId);
    }
  });

  const remainingHeroes = lineup
    .filter((heroId) => !placedHeroIds.has(heroId))
    .map((heroId, index) => ({
      heroId,
      assignedPosition: roleByHeroId.get(heroId) ?? index + 1,
    }));

  const unreservedOpenSlots: number[] = [];
  const otherOpenSlots: number[] = [];
  resolvedRoles.forEach((role, slotIndex) => {
    if (routed[slotIndex] !== undefined) {
      return;
    }
    if (role === null) {
      unreservedOpenSlots.push(slotIndex);
    } else {
      otherOpenSlots.push(slotIndex);
    }
  });

  const fallbackSlots = [...unreservedOpenSlots, ...otherOpenSlots];
  remainingHeroes.forEach((hero, index) => {
    const targetSlot = fallbackSlots[index];
    if (targetSlot !== undefined) {
      routed[targetSlot] = hero;
    }
  });

  return routed;
}
