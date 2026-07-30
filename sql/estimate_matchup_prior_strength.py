#!/usr/bin/env python3
"""Estimate MATCHUP_PRIOR_STRENGTH from the current SQLite data.

The script treats each unique hero matchup as a Beta-Binomial observation.
It is read-only: it does not modify the database or Rust source files.
"""

from __future__ import annotations

import argparse
import math
import sqlite3
import statistics
from dataclasses import dataclass
from pathlib import Path


DEFAULT_DATABASE = Path(__file__).resolve().parent / "database.db"
HERO_STRENGTH_WEIGHT = 0.5
EPSILON = 1e-6
PROFILE_LOG_LIKELIHOOD_DROP = 1.92


@dataclass(frozen=True)
class Matchup:
    games: int
    wins: int
    prior_winrate: float
    log_combinations: float


def clamp_probability(probability: float) -> float:
    return min(max(probability, EPSILON), 1.0 - EPSILON)


def logit(probability: float) -> float:
    probability = clamp_probability(probability)
    return math.log(probability / (1.0 - probability))


def sigmoid(value: float) -> float:
    if value >= 0.0:
        inverse = math.exp(-value)
        return 1.0 / (1.0 + inverse)

    exponential = math.exp(value)
    return exponential / (1.0 + exponential)


def hero_matchup_prior(hero_a_winrate: float, hero_b_winrate: float) -> float:
    return sigmoid(
        HERO_STRENGTH_WEIGHT
        * (logit(hero_a_winrate) - logit(hero_b_winrate))
    )


def load_hero_winrates(connection: sqlite3.Connection) -> dict[int, float]:
    rows = connection.execute(
        """
        SELECT hero_id, SUM(pick_count), SUM(win_count)
        FROM hero_rank_stats
        GROUP BY hero_id
        """
    ).fetchall()

    winrates: dict[int, float] = {}
    for hero_id, games, wins in rows:
        if games is None or wins is None or games <= 0:
            continue
        if wins < 0 or wins > games:
            raise ValueError(f"invalid rank stats for hero {hero_id}: {wins}/{games}")

        winrates[int(hero_id)] = float(wins) / float(games)

    return winrates


def load_unique_matchups(
    connection: sqlite3.Connection,
    hero_winrates: dict[int, float],
) -> tuple[list[Matchup], int, int, int]:
    directed_rows = connection.execute(
        """
        SELECT hero_a_id, hero_b_id, games_played, wins_for_a
        FROM hero_matchups
        WHERE games_played > 0
        """
    ).fetchall()

    canonical_rows: dict[tuple[int, int], tuple[int, int]] = {}
    duplicate_rows = 0
    inconsistent_pairs: set[tuple[int, int]] = set()

    for hero_a, hero_b, games, wins_for_a in directed_rows:
        hero_a = int(hero_a)
        hero_b = int(hero_b)
        games = int(games)
        wins_for_a = int(wins_for_a)

        if hero_a == hero_b or games <= 0 or wins_for_a < 0 or wins_for_a > games:
            continue

        lower_hero, upper_hero = sorted((hero_a, hero_b))
        wins_for_lower = wins_for_a if hero_a == lower_hero else games - wins_for_a
        key = (lower_hero, upper_hero)
        canonical_value = (games, wins_for_lower)

        existing = canonical_rows.get(key)
        if existing is None:
            canonical_rows[key] = canonical_value
        elif existing == canonical_value:
            duplicate_rows += 1
        else:
            inconsistent_pairs.add(key)

    matchups: list[Matchup] = []
    missing_hero_stats = 0

    for key, (games, wins) in canonical_rows.items():
        if key in inconsistent_pairs:
            continue

        hero_a, hero_b = key
        hero_a_winrate = hero_winrates.get(hero_a)
        hero_b_winrate = hero_winrates.get(hero_b)
        if hero_a_winrate is None or hero_b_winrate is None:
            missing_hero_stats += 1
            continue

        prior_winrate = hero_matchup_prior(hero_a_winrate, hero_b_winrate)
        log_combinations = (
            math.lgamma(games + 1.0)
            - math.lgamma(wins + 1.0)
            - math.lgamma(games - wins + 1.0)
        )
        matchups.append(Matchup(games, wins, prior_winrate, log_combinations))

    return matchups, len(directed_rows), duplicate_rows, len(inconsistent_pairs) + missing_hero_stats


def log_beta(alpha: float, beta: float) -> float:
    return math.lgamma(alpha) + math.lgamma(beta) - math.lgamma(alpha + beta)


def total_log_likelihood(matchups: list[Matchup], strength: float) -> float:
    if strength <= 0.0:
        return float("-inf")

    total = 0.0
    for matchup in matchups:
        alpha = strength * matchup.prior_winrate
        beta = strength * (1.0 - matchup.prior_winrate)
        total += matchup.log_combinations
        total += log_beta(matchup.wins + alpha, matchup.games - matchup.wins + beta)
        total -= log_beta(alpha, beta)

    return total


def log_spaced_values(minimum: float, maximum: float, count: int) -> list[float]:
    log_minimum = math.log(minimum)
    step = (math.log(maximum) - log_minimum) / (count - 1)
    return [math.exp(log_minimum + index * step) for index in range(count)]


def maximize_strength(
    matchups: list[Matchup],
    minimum: float,
    maximum: float,
    grid_points: int,
) -> tuple[float, float]:
    strengths = log_spaced_values(minimum, maximum, grid_points)
    scores = [total_log_likelihood(matchups, strength) for strength in strengths]
    best_index = max(range(len(scores)), key=scores.__getitem__)

    lower_index = max(0, best_index - 1)
    upper_index = min(len(strengths) - 1, best_index + 1)
    lower = math.log(strengths[lower_index])
    upper = math.log(strengths[upper_index])

    if lower_index == upper_index:
        return strengths[best_index], scores[best_index]

    for _ in range(80):
        first = (2.0 * lower + upper) / 3.0
        second = (lower + 2.0 * upper) / 3.0
        first_score = total_log_likelihood(matchups, math.exp(first))
        second_score = total_log_likelihood(matchups, math.exp(second))

        if first_score < second_score:
            lower = first
        else:
            upper = second

    best_strength = math.exp((lower + upper) / 2.0)
    return best_strength, total_log_likelihood(matchups, best_strength)


def profile_bound(
    matchups: list[Matchup],
    best_strength: float,
    best_score: float,
    boundary: float,
    lower_bound: bool,
) -> float | None:
    target = best_score - PROFILE_LOG_LIKELIHOOD_DROP
    boundary_score = total_log_likelihood(matchups, boundary)
    if boundary_score >= target:
        return None

    if lower_bound:
        low = math.log(boundary)
        high = math.log(best_strength)
    else:
        low = math.log(best_strength)
        high = math.log(boundary)

    for _ in range(70):
        middle = (low + high) / 2.0
        middle_score = total_log_likelihood(matchups, math.exp(middle))

        if lower_bound:
            if middle_score < target:
                low = middle
            else:
                high = middle
        elif middle_score >= target:
            low = middle
        else:
            high = middle

    return math.exp((low + high) / 2.0)


def suggested_strength(best_strength: float) -> float:
    if best_strength < 10.0:
        return float(round(best_strength))
    if best_strength < 100.0:
        return round(best_strength / 5.0) * 5.0
    return round(best_strength / 10.0) * 10.0


def format_bound(value: float | None, boundary: float, lower_bound: bool) -> str:
    if value is not None:
        return f"{value:.2f}"
    operator = "<=" if lower_bound else ">="
    return f"{operator} {boundary:g}"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Estimate the matchup prior strength from database.db."
    )
    parser.add_argument("--database", type=Path, default=DEFAULT_DATABASE)
    parser.add_argument("--min-strength", type=float, default=0.1)
    parser.add_argument("--max-strength", type=float, default=10_000.0)
    parser.add_argument("--grid-points", type=int, default=241)
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    database = args.database.resolve()

    if args.min_strength <= 0.0:
        raise SystemExit("--min-strength must be greater than zero")
    if args.max_strength <= args.min_strength:
        raise SystemExit("--max-strength must be greater than --min-strength")
    if args.grid_points < 3:
        raise SystemExit("--grid-points must be at least 3")
    if not database.is_file():
        raise SystemExit(f"database not found: {database}")

    connection = sqlite3.connect(f"file:{database.as_posix()}?mode=ro", uri=True)
    try:
        hero_winrates = load_hero_winrates(connection)
        matchups, directed_count, duplicate_count, skipped_count = load_unique_matchups(
            connection, hero_winrates
        )
    finally:
        connection.close()

    if not matchups:
        raise SystemExit("no valid matchup rows were found")

    best_strength, best_score = maximize_strength(
        matchups,
        args.min_strength,
        args.max_strength,
        args.grid_points,
    )
    lower = profile_bound(
        matchups,
        best_strength,
        best_score,
        args.min_strength,
        lower_bound=True,
    )
    upper = profile_bound(
        matchups,
        best_strength,
        best_score,
        args.max_strength,
        lower_bound=False,
    )

    game_counts = [matchup.games for matchup in matchups]
    current_score = total_log_likelihood(matchups, 20.0)
    recommendation = suggested_strength(best_strength)

    print(f"Database: {database}")
    print(f"Heroes with usable rank stats: {len(hero_winrates)}")
    print(f"Directed matchup rows: {directed_count}")
    print(f"Unique matchup pairs used: {len(matchups)}")
    print(f"Confirmed reciprocal duplicate rows: {duplicate_count}")
    print(f"Skipped inconsistent or incomplete pairs: {skipped_count}")
    print()
    print("Matchup game counts:")
    print(f"  median: {statistics.median(game_counts):.1f}")
    print(f"  mean: {statistics.fmean(game_counts):.1f}")
    print(f"  below 10: {sum(games < 10 for games in game_counts)}")
    print(f"  below 20: {sum(games < 20 for games in game_counts)}")
    print(f"  maximum: {max(game_counts)}")
    print()
    print(f"Best MATCHUP_PRIOR_STRENGTH: {best_strength:.4f}")
    print(
        "Approximate 95% profile range: "
        f"{format_bound(lower, args.min_strength, True)} to "
        f"{format_bound(upper, args.max_strength, False)}"
    )
    print(f"Suggested Rust constant: {recommendation:.1f}")
    print(f"Log-likelihood improvement over 20.0: {best_score - current_score:.3f}")


if __name__ == "__main__":
    main()
