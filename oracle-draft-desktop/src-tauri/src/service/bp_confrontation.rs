use crate::service::bp_recommendation::{
    BpPoolSnapshot, BpPoolState, DraftEvaluation, ScoredHeroChoice as Choice,
};
use crate::service::draft_sequence::{DraftSequence, Operation, Team, MAX_PICKS_PER_TEAM};
use std::collections::HashMap;

#[derive(Clone)]
struct State {
    step: usize,
    draft: BpPoolSnapshot,
}

impl State {
    fn from_live_pool(pools: &BpPoolState) -> Result<Self, String> {
        let draft = pools.snapshot()?;
        let step = draft.operation_count();
        if step > draft.sequence().len() {
            return Err(format!(
                "Draft step must not exceed {}.",
                draft.sequence().len()
            ));
        }

        let state = Self { step, draft };
        state.validate_progress()?;
        Ok(state)
    }

    fn validate_progress(&self) -> Result<(), String> {
        let (expected_radiant, expected_dire, expected_bans) =
            self.draft.sequence().expected_counts_before(self.step);
        let radiant = self.draft.picked_count(Team::Radiant.as_str())?;
        let dire = self.draft.picked_count(Team::Dire.as_str())?;

        if radiant != expected_radiant
            || dire != expected_dire
            || self.draft.banned_count() != expected_bans
        {
            return Err(format!(
                "Draft state does not match step {}: expected {expected_radiant} Radiant picks, \
                 {expected_dire} Dire picks, and {expected_bans} bans; found {radiant}, {dire}, \
                 and {}.",
                self.step,
                self.draft.banned_count()
            ));
        }

        Ok(())
    }

    fn operation(&self) -> Option<Operation> {
        self.draft.sequence().get(self.step)
    }

    fn is_terminal(&self) -> bool {
        self.step >= self.draft.sequence().len()
    }

    fn scored_choices_into(
        &self,
        position_utility_weight: f64,
        skip_banned: bool,
        out: &mut Vec<Choice>,
    ) -> Result<(), String> {
        let operation = self
            .operation()
            .ok_or_else(|| "The draft is already complete.".to_string())?;

        // A ban is valuable when it removes a strong choice from the opponent.
        let policy_team = match operation {
            Operation::Pick(team) => team,
            Operation::Ban(team) => team.opponent(),
        };
        let position = self.draft.picked_count(policy_team.as_str())?;
        if position >= MAX_PICKS_PER_TEAM {
            self.draft.append_unpicked_zero_choices(skip_banned, out);
            return Ok(());
        }
        self.draft.append_scored_choices(
            policy_team.as_str(),
            position,
            position_utility_weight,
            skip_banned,
            out,
        )
    }

    fn scored_choices(&self, position_utility_weight: f64) -> Result<Vec<Choice>, String> {
        let mut choices = Vec::new();
        self.scored_choices_into(position_utility_weight, false, &mut choices)?;
        choices.sort_by(compare_choices);
        Ok(choices)
    }

    fn choice_cache_key(&self) -> Result<ChoiceCacheKey, String> {
        let operation = self
            .operation()
            .ok_or_else(|| "The draft is already complete.".to_string())?;
        let policy_team = match operation {
            Operation::Pick(team) => team,
            Operation::Ban(team) => team.opponent(),
        };
        let (radiant_ids, radiant_len) = self.draft.lineup_array(Team::Radiant.as_str())?;
        let (dire_ids, dire_len) = self.draft.lineup_array(Team::Dire.as_str())?;

        Ok(ChoiceCacheKey {
            radiant: LineupKey::from_array(radiant_ids, radiant_len),
            dire: LineupKey::from_array(dire_ids, dire_len),
            policy_team,
        })
    }

    fn apply_in_place(&mut self, choice: Choice) -> Result<(), String> {
        let operation = self
            .operation()
            .ok_or_else(|| "The draft is already complete.".to_string())?;
        match operation {
            Operation::Pick(team) => {
                let position = self.draft.picked_count(team.as_str())?;
                self.draft
                    .select_hero_by_idx(choice.hero_id, choice.hero_idx, team.as_str(), position)?;
            }
            Operation::Ban(_) => self.draft.ban_hero_by_idx(choice.hero_id, choice.hero_idx)?,
        }
        self.step += 1;
        Ok(())
    }

    fn apply(&self, choice: Choice) -> Result<Self, String> {
        let mut next = self.clone();
        next.apply_in_place(choice)?;
        Ok(next)
    }

    fn radiant_value(&self, scale: f64, position_weight: f64) -> Result<f64, String> {
        Ok((self.draft.radiant_advantage(position_weight)? / scale).tanh())
    }
}

#[inline]
fn compare_choices(left: &Choice, right: &Choice) -> std::cmp::Ordering {
    right
        .utility
        .total_cmp(&left.utility)
        .then_with(|| left.hero_id.cmp(&right.hero_id))
}

#[cfg(test)]
fn position_utility_adjustment(
    current_score: f64,
    candidate_score: f64,
    current_pick_count: usize,
    weight: f64,
) -> f64 {
    let after_pick_count = (current_pick_count + 1).min(MAX_PICKS_PER_TEAM);
    let progress = after_pick_count as f64 / MAX_PICKS_PER_TEAM as f64;
    weight * progress * (candidate_score - current_score)
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct LineupKey {
    len: u8,
    ids: [i32; MAX_PICKS_PER_TEAM],
}

impl LineupKey {
    fn from_array(ids: [i32; MAX_PICKS_PER_TEAM], len: usize) -> Self {
        Self {
            len: len as u8,
            ids,
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct ChoiceCacheKey {
    radiant: LineupKey,
    dire: LineupKey,
    policy_team: Team,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MctsConfig {
    pub(crate) iterations: usize,
    pub(crate) c_puct: f64,
    pub(crate) prior_temperature: f64,
    pub(crate) uniform_prior_mix: f64,
    pub(crate) value_scale: f64,
    /// Relative contribution of position coverage to the leaf evaluation.
    pub(crate) position_weight: f64,
    /// Position-based marginal adjustment applied to action utility and priors.
    pub(crate) position_utility_weight: f64,
    /// Actions available to PUCT before a node has received any visits.
    pub(crate) initial_active_actions: usize,
    /// Adds `coefficient * visits.powf(exponent)` actions to the active prefix.
    pub(crate) widening_coefficient: f64,
    pub(crate) widening_exponent: f64,
    /// Rollouts sample only among this many highest-prior legal actions.
    pub(crate) rollout_candidate_limit: usize,
    /// Keeps repeated searches and tests reproducible for the same position.
    pub(crate) rollout_seed: u64,
}

impl Default for MctsConfig {
    fn default() -> Self {
        Self {
            iterations: 1_000,
            c_puct: 1.5,
            prior_temperature: 1.0,
            uniform_prior_mix: 0.1,
            value_scale: 0.12,
            position_weight: 0.008,
            position_utility_weight: 0.08,
            initial_active_actions: 8,
            widening_coefficient: 1.5,
            widening_exponent: 0.5,
            rollout_candidate_limit: 8,
            rollout_seed: 0x5eed_5eed_d07a_2026,
        }
    }
}

impl MctsConfig {
    fn validate(self) -> Result<(), String> {
        if self.iterations == 0 {
            return Err("MCTS iterations must be greater than zero.".to_string());
        }
        if !self.c_puct.is_finite() || self.c_puct < 0.0 {
            return Err("c_puct must be finite and non-negative.".to_string());
        }
        if !self.prior_temperature.is_finite() || self.prior_temperature <= 0.0 {
            return Err("Prior temperature must be finite and positive.".to_string());
        }
        if !self.uniform_prior_mix.is_finite() || !(0.0..=1.0).contains(&self.uniform_prior_mix) {
            return Err("Uniform prior mix must be between 0 and 1.".to_string());
        }
        if !self.value_scale.is_finite() || self.value_scale <= 0.0 {
            return Err("Value scale must be finite and positive.".to_string());
        }
        if !self.position_weight.is_finite() || self.position_weight < 0.0 {
            return Err("Position weight must be finite and non-negative.".to_string());
        }
        if !self.position_utility_weight.is_finite() || self.position_utility_weight < 0.0 {
            return Err("Position utility weight must be finite and non-negative.".to_string());
        }
        if self.initial_active_actions == 0 {
            return Err("Initial active actions must be greater than zero.".to_string());
        }
        if !self.widening_coefficient.is_finite() || self.widening_coefficient < 0.0 {
            return Err("Widening coefficient must be finite and non-negative.".to_string());
        }
        if !self.widening_exponent.is_finite() || !(0.0..=1.0).contains(&self.widening_exponent) {
            return Err("Widening exponent must be between 0 and 1.".to_string());
        }
        if self.rollout_candidate_limit == 0 {
            return Err("Rollout candidate limit must be greater than zero.".to_string());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MctsChoiceResult {
    pub(crate) hero_id: i32,
    pub(crate) visits: u64,
    pub(crate) mean_value: f64,
    pub(crate) prior: f64,
    pub(crate) local_utility: f64,
    pub(crate) base_utility: f64,
    pub(crate) position_adjustment: f64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MctsReport {
    pub(crate) iterations: usize,
    pub(crate) nodes: usize,
    pub(crate) choices: Vec<MctsChoiceResult>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DraftOperationView {
    pub(crate) team: String,
    pub(crate) action: String,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DraftStatus {
    pub(crate) step: usize,
    pub(crate) total_steps: usize,
    pub(crate) current_team: Option<String>,
    pub(crate) current_action: Option<String>,
    pub(crate) complete: bool,
    pub(crate) sequence: Vec<DraftOperationView>,
    pub(crate) radiant: Vec<i32>,
    pub(crate) dire: Vec<i32>,
    pub(crate) radiant_positions: [Option<i32>; MAX_PICKS_PER_TEAM],
    pub(crate) dire_positions: [Option<i32>; MAX_PICKS_PER_TEAM],
    pub(crate) radiant_bans: Vec<i32>,
    pub(crate) dire_bans: Vec<i32>,
}

fn operation_view(operation: Operation) -> DraftOperationView {
    DraftOperationView {
        team: operation.team().as_str().to_string(),
        action: match operation {
            Operation::Pick(_) => "pick",
            Operation::Ban(_) => "ban",
        }
        .to_string(),
    }
}

pub(crate) fn generate_sequence(
    operations: Vec<DraftOperationView>,
) -> Result<DraftSequence, String> {
    let operations = operations
        .into_iter()
        .enumerate()
        .map(|(index, operation)| {
            let team = match operation.team.as_str() {
                "radiant" => Team::Radiant,
                "dire" => Team::Dire,
                _ => {
                    return Err(format!(
                        "Operation {} has invalid team '{}'.",
                        index + 1,
                        operation.team
                    ))
                }
            };

            match operation.action.as_str() {
                "pick" => Ok(Operation::Pick(team)),
                "ban" => Ok(Operation::Ban(team)),
                _ => Err(format!(
                    "Operation {} has invalid action '{}'.",
                    index + 1,
                    operation.action
                )),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;

    DraftSequence::generate(operations)
}

pub(crate) fn set_draft_sequence(
    pools: &BpPoolState,
    operations: Vec<DraftOperationView>,
) -> Result<DraftStatus, String> {
    pools.set_sequence(generate_sequence(operations)?)?;
    draft_status(pools)
}

pub(crate) fn draft_status(pools: &BpPoolState) -> Result<DraftStatus, String> {
    let state = State::from_live_pool(pools)?;
    let current_operation = state.operation();
    let mut banned_ids = state.draft.banned_ids().into_iter();
    let mut radiant_bans = Vec::new();
    let mut dire_bans = Vec::new();

    for operation in state.draft.sequence().iter().take(state.step) {
        if let Operation::Ban(team) = operation {
            let hero_id = banned_ids
                .next()
                .ok_or_else(|| "Draft ban history is incomplete.".to_string())?;
            match team {
                Team::Radiant => radiant_bans.push(hero_id),
                Team::Dire => dire_bans.push(hero_id),
            }
        }
    }

    Ok(DraftStatus {
        step: state.step,
        total_steps: state.draft.sequence().len(),
        current_team: current_operation.map(|operation| operation.team().as_str().to_string()),
        current_action: current_operation.map(|operation| {
            match operation {
                Operation::Pick(_) => "pick",
                Operation::Ban(_) => "ban",
            }
            .to_string()
        }),
        complete: state.is_terminal(),
        sequence: state
            .draft
            .sequence()
            .iter()
            .copied()
            .map(operation_view)
            .collect(),
        radiant: state.draft.lineup_ids(Team::Radiant.as_str())?,
        dire: state.draft.lineup_ids(Team::Dire.as_str())?,
        radiant_positions: state
            .draft
            .assign_lineup_positions(Team::Radiant.as_str())?
            .positions,
        dire_positions: state
            .draft
            .assign_lineup_positions(Team::Dire.as_str())?
            .positions,
        radiant_bans,
        dire_bans,
    })
}

pub(crate) fn apply_choice(pools: &BpPoolState, hero_id: i32) -> Result<DraftStatus, String> {
    let state = State::from_live_pool(pools)?;
    let operation = state
        .operation()
        .ok_or_else(|| "The draft is already complete.".to_string())?;
    let is_picked = state
        .draft
        .lineup_ids(Team::Radiant.as_str())?
        .into_iter()
        .chain(state.draft.lineup_ids(Team::Dire.as_str())?)
        .any(|picked_id| picked_id == hero_id);

    if is_picked || state.draft.is_banned(hero_id) {
        return Err("The hero has already been picked or banned.".to_string());
    }

    match operation {
        Operation::Pick(team) => {
            let position = state.draft.picked_count(team.as_str())?;
            pools.select_hero(hero_id, team.as_str(), position)?;
        }
        Operation::Ban(_) => pools.ban_hero(hero_id)?,
    }

    draft_status(pools)
}

pub(crate) fn undo_choice(pools: &BpPoolState) -> Result<DraftStatus, String> {
    pools.undo_last_operation()?;
    draft_status(pools)
}

pub(crate) fn evaluate_draft(
    pools: &BpPoolState,
    value_scale: Option<f64>,
) -> Result<DraftEvaluation, String> {
    let defaults = MctsConfig::default();
    let scale = value_scale.unwrap_or(defaults.value_scale);
    let snapshot = pools.snapshot()?;
    snapshot.evaluate_draft(defaults.position_weight, scale)
}

pub(crate) struct PreparedSearch {
    root: State,
    config: MctsConfig,
}

pub(crate) fn prepare_search(
    pools: &BpPoolState,
    config: MctsConfig,
) -> Result<PreparedSearch, String> {
    config.validate()?;
    let root = State::from_live_pool(pools)?;
    if root.is_terminal() {
        return Err("The draft is already complete.".to_string());
    }

    Ok(PreparedSearch { root, config })
}

pub(crate) fn run_prepared_search(prepared: PreparedSearch) -> Result<MctsReport, String> {
    let mut search = Search::new(prepared.root, prepared.config);
    search.run()?;
    search.report()
}

struct Edge {
    choice: Choice,
    prior: f64,
    visits: u64,
    value_sum: f64,
    child: Option<usize>,
}

impl Edge {
    fn radiant_mean_value(&self) -> f64 {
        if self.visits == 0 {
            0.0
        } else {
            self.value_sum / self.visits as f64
        }
    }
}

struct Node {
    state: State,
    visits: u64,
    expanded: bool,
    edges: Vec<Edge>,
}

impl Node {
    fn new(state: State) -> Self {
        Self {
            state,
            visits: 0,
            expanded: false,
            edges: Vec::new(),
        }
    }
}

struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^= value >> 31;

        ((value >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64))
    }
}

struct Search {
    config: MctsConfig,
    root_total_picks: usize,
    nodes: Vec<Node>,
    choice_cache: HashMap<ChoiceCacheKey, Vec<Choice>>,
    rollout_rng: DeterministicRng,
    rollout_candidates: Vec<Choice>,
    utilities_scratch: Vec<f64>,
    priors_scratch: Vec<f64>,
    node_path_scratch: Vec<usize>,
    edge_path_scratch: Vec<(usize, usize)>,
}

impl Search {
    fn new(root: State, config: MctsConfig) -> Self {
        let rollout_rng = DeterministicRng::new(config.rollout_seed);
        let root_total_picks = root.draft.picked_count("radiant").unwrap_or(0)
            + root.draft.picked_count("dire").unwrap_or(0);
        Self {
            config,
            root_total_picks,
            nodes: vec![Node::new(root)],
            choice_cache: HashMap::new(),
            rollout_rng,
            rollout_candidates: Vec::with_capacity(160),
            utilities_scratch: Vec::with_capacity(160),
            priors_scratch: Vec::with_capacity(160),
            node_path_scratch: Vec::with_capacity(32),
            edge_path_scratch: Vec::with_capacity(32),
        }
    }

    fn run(&mut self) -> Result<(), String> {
        self.expand(0)?;
        if self.nodes[0].edges.is_empty() {
            return Err("No legal draft choices are available.".to_string());
        }

        for _ in 0..self.config.iterations {
            self.simulate()?;
        }
        Ok(())
    }

    fn simulate(&mut self) -> Result<(), String> {
        let mut node_index = 0;
        self.node_path_scratch.clear();
        self.node_path_scratch.push(0);
        self.edge_path_scratch.clear();

        let value = loop {
            if self.nodes[node_index].state.is_terminal() {
                break self.nodes[node_index]
                    .state
                    .radiant_value(self.config.value_scale, self.config.position_weight)?;
            }

            if !self.nodes[node_index].expanded {
                self.expand(node_index)?;
                let state = self.nodes[node_index].state.clone();
                break self.rollout_value(&state)?;
            }

            if self.nodes[node_index].edges.is_empty() {
                break self.nodes[node_index]
                    .state
                    .radiant_value(self.config.value_scale, self.config.position_weight)?;
            }

            let edge_index = self.select_edge(node_index);
            self.edge_path_scratch.push((node_index, edge_index));

            let child = self.nodes[node_index].edges[edge_index].child;
            node_index = match child {
                Some(child_index) => child_index,
                None => {
                    let choice = self.nodes[node_index].edges[edge_index].choice;
                    let child_state = self.nodes[node_index].state.apply(choice)?;
                    let child_index = self.nodes.len();
                    self.nodes.push(Node::new(child_state));
                    self.nodes[node_index].edges[edge_index].child = Some(child_index);
                    child_index
                }
            };
            self.node_path_scratch.push(node_index);
        };

        for &index in &self.node_path_scratch {
            self.nodes[index].visits += 1;
        }
        for &(parent_index, edge_index) in &self.edge_path_scratch {
            let edge = &mut self.nodes[parent_index].edges[edge_index];
            edge.visits += 1;
            edge.value_sum += value;
        }

        Ok(())
    }

    fn expand(&mut self, node_index: usize) -> Result<(), String> {
        let key = {
            let state = &self.nodes[node_index].state;
            let key = state.choice_cache_key()?;
            if !self.choice_cache.contains_key(&key) {
                self.choice_cache.insert(
                    key,
                    state.scored_choices(self.config.position_utility_weight)?,
                );
            }
            key
        };

        let cached = self
            .choice_cache
            .get(&key)
            .expect("choice cache entry inserted above");
        let state = &self.nodes[node_index].state;

        self.utilities_scratch.clear();
        self.rollout_candidates.clear();
        for &choice in cached {
            if !state.draft.is_banned_idx(choice.hero_idx) {
                self.rollout_candidates.push(choice);
                self.utilities_scratch.push(choice.utility);
            }
        }

        utilities_to_priors_into(
            &self.utilities_scratch,
            self.config.prior_temperature,
            self.config.uniform_prior_mix,
            &mut self.priors_scratch,
        )?;

        self.nodes[node_index].edges = self
            .rollout_candidates
            .iter()
            .zip(self.priors_scratch.iter().copied())
            .map(|(&choice, prior)| Edge {
                choice,
                prior,
                visits: 0,
                value_sum: 0.0,
                child: None,
            })
            .collect();
        self.nodes[node_index].expanded = true;
        Ok(())
    }

    /// Follows the prior-weighted policy to the end of the 24-step draft so
    /// every leaf is evaluated symmetrically on complete 5v5 lineups.
    fn rollout_value(&mut self, state: &State) -> Result<f64, String> {
        if state.is_terminal() {
            return state.radiant_value(self.config.value_scale, self.config.position_weight);
        }

        let mut rollout = state.clone();
        while !rollout.is_terminal() {
            let choice = self.sample_rollout_choice_for_state(&rollout)?;
            rollout.apply_in_place(choice)?;
        }
        rollout.radiant_value(self.config.value_scale, self.config.position_weight)
    }

    fn collect_cached_rollout_top_k(
        cached: &[Choice],
        draft: &BpPoolSnapshot,
        limit: usize,
        out_candidates: &mut Vec<Choice>,
        out_utilities: &mut Vec<f64>,
    ) {
        out_candidates.clear();
        out_utilities.clear();
        for &choice in cached {
            if !draft.is_banned_idx(choice.hero_idx) {
                out_candidates.push(choice);
                out_utilities.push(choice.utility);
                if out_candidates.len() >= limit {
                    break;
                }
            }
        }
    }

    fn sample_rollout_choice_for_state(&mut self, state: &State) -> Result<Choice, String> {
        let key = state.choice_cache_key()?;
        let limit = self.config.rollout_candidate_limit;

        if let Some(cached) = self.choice_cache.get(&key) {
            Self::collect_cached_rollout_top_k(
                cached,
                &state.draft,
                limit,
                &mut self.rollout_candidates,
                &mut self.utilities_scratch,
            );
        } else {
            let total_picks = usize::from(key.radiant.len) + usize::from(key.dire.len);
            if total_picks <= self.root_total_picks + 2 {
                // Shallow rollout states are revisited heavily across iterations, so caching them pays off.
                let scored = state.scored_choices(self.config.position_utility_weight)?;
                Self::collect_cached_rollout_top_k(
                    &scored,
                    &state.draft,
                    limit,
                    &mut self.rollout_candidates,
                    &mut self.utilities_scratch,
                );
                self.choice_cache.insert(key, scored);
            } else {
                // Deep rollout states are mostly one-off paths: score into a scratch buffer
                // and select top-K in linear time instead of full sorting + allocating into cache.
                state.scored_choices_into(
                    self.config.position_utility_weight,
                    true,
                    &mut self.rollout_candidates,
                )?;
                if self.rollout_candidates.len() > limit {
                    self.rollout_candidates
                        .select_nth_unstable_by(limit, compare_choices);
                    self.rollout_candidates.truncate(limit);
                }
                self.rollout_candidates.sort_by(compare_choices);
                self.utilities_scratch.clear();
                for choice in &self.rollout_candidates {
                    self.utilities_scratch.push(choice.utility);
                }
            }
        }

        if self.rollout_candidates.is_empty() {
            return Err("No legal rollout choices are available.".to_string());
        }

        utilities_to_priors_into(
            &self.utilities_scratch,
            self.config.prior_temperature,
            self.config.uniform_prior_mix,
            &mut self.priors_scratch,
        )?;
        let index = sample_weighted_index(&self.priors_scratch, &mut self.rollout_rng)
            .expect("non-empty rollout priors checked above");
        Ok(self.rollout_candidates[index])
    }

    fn select_edge(&self, node_index: usize) -> usize {
        let node = &self.nodes[node_index];
        let actor = node
            .state
            .operation()
            .expect("only non-terminal nodes select an edge")
            .team();

        let mut best_index = 0;
        let mut best_score = f64::NEG_INFINITY;
        let active_count = progressive_width(
            node.edges.len(),
            node.visits,
            self.config.initial_active_actions,
            self.config.widening_coefficient,
            self.config.widening_exponent,
        );
        for (index, edge) in node.edges.iter().take(active_count).enumerate() {
            let score = puct_score(
                edge.radiant_mean_value(),
                edge.prior,
                node.visits,
                edge.visits,
                actor,
                self.config.c_puct,
            );
            if score > best_score {
                best_index = index;
                best_score = score;
            }
        }
        best_index
    }

    fn report(&self) -> Result<MctsReport, String> {
        let root = &self.nodes[0];
        let actor = root
            .state
            .operation()
            .ok_or_else(|| "The draft is already complete.".to_string())?
            .team();
        let mut choices: Vec<_> = root
            .edges
            .iter()
            .map(|edge| MctsChoiceResult {
                hero_id: edge.choice.hero_id,
                visits: edge.visits,
                mean_value: actor.radiant_sign() * edge.radiant_mean_value(),
                prior: edge.prior,
                local_utility: edge.choice.utility,
                base_utility: edge.choice.base_utility,
                position_adjustment: edge.choice.position_adjustment,
            })
            .collect();

        choices.sort_by(|left, right| {
            right
                .visits
                .cmp(&left.visits)
                .then_with(|| right.mean_value.total_cmp(&left.mean_value))
                .then_with(|| right.prior.total_cmp(&left.prior))
        });

        Ok(MctsReport {
            iterations: self.config.iterations,
            nodes: self.nodes.len(),
            choices,
        })
    }
}

fn progressive_width(
    total_actions: usize,
    visits: u64,
    initial_actions: usize,
    coefficient: f64,
    exponent: f64,
) -> usize {
    if total_actions == 0 {
        return 0;
    }

    let additional = (coefficient * (visits as f64).powf(exponent)).floor() as usize;
    initial_actions
        .saturating_add(additional)
        .clamp(1, total_actions)
}

fn sample_weighted_index(weights: &[f64], rng: &mut DeterministicRng) -> Option<usize> {
    if weights.is_empty() {
        return None;
    }

    let target = rng.next_f64() * weights.iter().sum::<f64>();
    let mut cumulative = 0.0;
    for (index, weight) in weights.iter().enumerate() {
        cumulative += weight;
        if target <= cumulative {
            return Some(index);
        }
    }

    Some(weights.len() - 1)
}

fn puct_score(
    radiant_q: f64,
    prior: f64,
    parent_visits: u64,
    edge_visits: u64,
    actor: Team,
    c_puct: f64,
) -> f64 {
    let actor_q = actor.radiant_sign() * radiant_q;
    let exploration =
        c_puct * prior * (parent_visits.max(1) as f64).sqrt() / (1.0 + edge_visits as f64);
    actor_q + exploration
}

fn utilities_to_priors_into(
    utilities: &[f64],
    temperature: f64,
    uniform_mix: f64,
    out: &mut Vec<f64>,
) -> Result<(), String> {
    out.clear();
    if utilities.is_empty() {
        return Ok(());
    }
    if !temperature.is_finite() || temperature <= 0.0 {
        return Err("Prior temperature must be finite and positive.".to_string());
    }
    if !uniform_mix.is_finite() || !(0.0..=1.0).contains(&uniform_mix) {
        return Err("Uniform prior mix must be between 0 and 1.".to_string());
    }
    if utilities.iter().any(|utility| !utility.is_finite()) {
        return Err("All utilities must be finite.".to_string());
    }

    let len = utilities.len() as f64;
    let mean = utilities.iter().sum::<f64>() / len;
    let variance = utilities
        .iter()
        .map(|utility| (utility - mean).powi(2))
        .sum::<f64>()
        / len;
    let deviation = variance.sqrt();

    let mut max_logit = f64::NEG_INFINITY;
    for &utility in utilities {
        let logit = if deviation <= f64::EPSILON {
            0.0
        } else {
            (utility - mean) / deviation / temperature
        };
        max_logit = max_logit.max(logit);
        out.push(logit);
    }

    let mut weight_sum = 0.0;
    for slot in out.iter_mut() {
        let weight = (*slot - max_logit).exp();
        *slot = weight;
        weight_sum += weight;
    }

    let uniform = 1.0 / len;
    for slot in out.iter_mut() {
        let softmax = *slot / weight_sum;
        *slot = (1.0 - uniform_mix) * softmax + uniform_mix * uniform;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utilities_to_priors(
        utilities: &[f64],
        temperature: f64,
        uniform_mix: f64,
    ) -> Result<Vec<f64>, String> {
        let mut priors = Vec::with_capacity(utilities.len());
        utilities_to_priors_into(utilities, temperature, uniform_mix, &mut priors)?;
        Ok(priors)
    }

    #[test]
    fn progressive_widening_opens_more_actions_with_visits() {
        assert_eq!(progressive_width(127, 0, 8, 1.5, 0.5), 8);
        assert_eq!(progressive_width(127, 100, 8, 1.5, 0.5), 23);
        assert_eq!(progressive_width(127, 10_000, 8, 1.5, 0.5), 127);
    }

    #[test]
    fn rollout_rng_is_reproducible() {
        let mut first = DeterministicRng::new(42);
        let mut second = DeterministicRng::new(42);
        for _ in 0..20 {
            assert_eq!(first.next_f64(), second.next_f64());
        }
    }

    #[test]
    fn weighted_sampling_prefers_higher_weights() {
        let mut rng = DeterministicRng::new(7);
        let mut counts = [0; 3];
        for _ in 0..10_000 {
            let index = sample_weighted_index(&[0.75, 0.20, 0.05], &mut rng).unwrap();
            counts[index] += 1;
        }

        assert!(counts[0] > counts[1]);
        assert!(counts[1] > counts[2]);
    }

    #[test]
    fn higher_utility_has_higher_prior() {
        let priors = utilities_to_priors(&[20.0, 10.0, 5.0], 1.0, 0.1).unwrap();
        assert!(priors[0] > priors[1]);
        assert!(priors[1] > priors[2]);
        assert!((priors.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn position_conflict_penalty_grows_later_in_the_draft() {
        let early = position_utility_adjustment(1.0, 0.2, 1, 0.1);
        let late = position_utility_adjustment(1.0, 0.2, 4, 0.1);

        assert!(early < 0.0);
        assert!(late < early);
    }

    #[test]
    fn position_utility_is_neutral_when_coverage_is_unchanged() {
        assert_eq!(position_utility_adjustment(1.0, 1.0, 4, 0.1), 0.0);
    }

    #[test]
    fn sequence_view_generator_validates_external_values() {
        let mut operations = vec![
            DraftOperationView {
                team: "radiant".to_string(),
                action: "ban".to_string(),
            };
            24
        ];
        operations[0] = DraftOperationView {
            team: "dire".to_string(),
            action: "pick".to_string(),
        };

        let sequence = generate_sequence(operations).unwrap();
        assert_eq!(sequence.get(0), Some(Operation::Pick(Team::Dire)));

        let invalid = vec![
            DraftOperationView {
                team: "unknown".to_string(),
                action: "ban".to_string(),
            };
            24
        ];
        assert!(generate_sequence(invalid).is_err());
    }

    #[test]
    fn synergy_affects_both_pick_and_ban_while_keeping_role_penalty_dominant() {
        let pools = BpPoolState::default();
        pools
            .create([false, false, false, false, false, false, true, true])
            .unwrap();

        let empty_pick_state = State::from_live_pool(&pools).unwrap();
        let mut custom_ops = vec![
            DraftOperationView {
                team: "radiant".to_string(),
                action: "ban".to_string(),
            };
            24
        ];
        custom_ops[0] = DraftOperationView {
            team: "radiant".to_string(),
            action: "pick".to_string(),
        };
        custom_ops[1] = DraftOperationView {
            team: "dire".to_string(),
            action: "ban".to_string(),
        };
        custom_ops[2] = DraftOperationView {
            team: "radiant".to_string(),
            action: "pick".to_string(),
        };
        // Last 5 dire picks + 3 radiant picks so sequence validates cleanly (5 picks per team).
        let mut radiant_picks = 2;
        let mut dire_picks = 0;
        for op in custom_ops.iter_mut().skip(3) {
            if radiant_picks < 5 {
                *op = DraftOperationView {
                    team: "radiant".to_string(),
                    action: "pick".to_string(),
                };
                radiant_picks += 1;
            } else if dire_picks < 5 {
                *op = DraftOperationView {
                    team: "dire".to_string(),
                    action: "pick".to_string(),
                };
                dire_picks += 1;
            }
        }
        pools.set_sequence(generate_sequence(custom_ops).unwrap()).unwrap();

        let position_utility_weight = MctsConfig::default().position_utility_weight;
        let base_state = State::from_live_pool(&pools).unwrap();
        let base_io = base_state
            .scored_choices(position_utility_weight)
            .unwrap()
            .into_iter()
            .find(|c| c.hero_id == 91)
            .unwrap();
        let base_ban_io = empty_pick_state
            .scored_choices(position_utility_weight)
            .unwrap()
            .into_iter()
            .find(|c| c.hero_id == 91)
            .unwrap();

        // Step 0: Radiant picks Leshrac (52). Now step 1 is Dire Ban.
        apply_choice(&pools, 52).unwrap();
        let ban_state = State::from_live_pool(&pools).unwrap();
        let ban_io = ban_state
            .scored_choices(position_utility_weight)
            .unwrap()
            .into_iter()
            .find(|c| c.hero_id == 91)
            .unwrap();
        assert!(
            ban_io.base_utility - base_ban_io.base_utility > 0.03,
            "banning Io after enemy picks Leshrac should gain synergy urgency"
        );

        // Step 1: Dire bans an unrelated hero (e.g. Anti-Mage 1); now step 2 is Radiant Pick.
        apply_choice(&pools, 1).unwrap();
        let pick_state = State::from_live_pool(&pools).unwrap();
        let pick_io = pick_state
            .scored_choices(position_utility_weight)
            .unwrap()
            .into_iter()
            .find(|c| c.hero_id == 91)
            .unwrap();
        assert!(
            pick_io.base_utility - base_io.base_utility > 0.03,
            "picking Io alongside Leshrac should gain synergy utility"
        );

        // Also ensure [Winter Wyvern (112), Techies (105)] still keeps Dazzle (50) negative overall.
        pools
            .reset([false, false, false, false, false, false, true, true])
            .unwrap();
        apply_choice(&pools, 112).unwrap();
        apply_choice(&pools, 1).unwrap();
        apply_choice(&pools, 105).unwrap();
        let ww_techies_state = State::from_live_pool(&pools).unwrap();
        let dazzle = ww_techies_state
            .scored_choices(position_utility_weight)
            .unwrap()
            .into_iter()
            .find(|c| c.hero_id == 50)
            .unwrap();
        assert!(
            dazzle.utility < -0.05 && dazzle.position_adjustment < -0.10,
            "Dazzle must remain strongly penalized after [WW, Techies], got {dazzle:?}"
        );
    }

    #[test]
    fn step24_pure_counter_avoids_broodmother_into_earthshaker() {
        let pools = BpPoolState::default();
        pools
            .create([false, false, false, false, false, false, true, true])
            .unwrap();

        for (pos, &hero_id) in [121, 7, 135, 41, 110].iter().enumerate() {
            pools.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [38, 114, 112, 105].iter().enumerate() {
            pools.select_hero(hero_id, "dire", pos).unwrap();
        }
        for &banned_id in &[82, 32, 44, 66, 88, 136, 113, 57, 92, 50, 102, 56, 111, 62] {
            pools.ban_hero(banned_id).unwrap();
        }

        let config = MctsConfig {
            iterations: 10_000,
            ..MctsConfig::default()
        };
        let prepared = prepare_search(&pools, config).unwrap();
        let report = run_prepared_search(prepared).unwrap();

        let brood_rank = report
            .choices
            .iter()
            .position(|choice| choice.hero_id == 61)
            .unwrap()
            + 1;

        assert!(
            brood_rank >= 10,
            "expected Broodmother(61) out of top recommendations vs Earthshaker(7), got rank #{brood_rank}"
        );

        // With `value_scale = 0.12`, MCTS leaf Q-values span meaningful [-1, 1] magnitude.
        assert!(
            report.choices[0].mean_value > 0.10,
            "expected calibrated top mean_value > 0.10 with value_scale=0.12, got {}",
            report.choices[0].mean_value
        );

        let live_eval = evaluate_draft(&pools, None).unwrap();
        assert!((live_eval.radiant_value - (live_eval.advantage / 0.12).tanh()).abs() < 1e-12);
    }

    #[test]
    fn step1_empty_draft_prefers_broad_meta_over_niche_specialists() {
        let pools = BpPoolState::default();
        pools
            .create([false, false, false, false, false, false, true, true])
            .unwrap();

        let config = MctsConfig {
            iterations: 10_000,
            ..MctsConfig::default()
        };
        let prepared = prepare_search(&pools, config).unwrap();
        let report = run_prepared_search(prepared).unwrap();

        let top5_ids: Vec<i32> = report.choices.iter().take(5).map(|c| c.hero_id).collect();
        assert!(
            !top5_ids.contains(&82) && !top5_ids.contains(&92) && !top5_ids.contains(&61) && !top5_ids.contains(&113),
            "expected Meepo(82), Visage(92), Broodmother(61), and Arc Warden(113) out of Step 1 top 5, got {top5_ids:?}"
        );
        // Symmetric empty-board full 5v5 rollout should stay centered near 0.0 (50% balance),
        // rather than collapsing to -0.52 from early truncated 1v1 rollouts.
        assert!(
            report.choices[0].mean_value.abs() < 0.15,
            "expected near-zero empty-board Step 1 Q, got {}",
            report.choices[0].mean_value
        );

        // Verify Radiant's first Pick (after 7 neutral bans) places broad meta picks ahead of niche picks.
        let pick_pools = BpPoolState::default();
        pick_pools
            .create([false, false, false, false, false, false, true, true])
            .unwrap();
        for ban_id in [1, 2, 3, 4, 5, 6, 8] {
            pick_pools.ban_hero(ban_id).unwrap();
        }
        let pick_report = run_prepared_search(prepare_search(&pick_pools, config).unwrap()).unwrap();
        let pick_top5: Vec<i32> = pick_report.choices.iter().take(5).map(|c| c.hero_id).collect();
        assert!(
            pick_top5.contains(&44)
                || pick_top5.contains(&32)
                || pick_top5.contains(&50)
                || pick_top5.contains(&102)
                || pick_top5.contains(&57),
            "expected broad meta hero (PA/Riki/Dazzle/Abaddon/Omniknight) in First Pick top 5, got {pick_top5:?}"
        );
        assert!(
            !pick_top5.contains(&82)
                && !pick_top5.contains(&92)
                && !pick_top5.contains(&61)
                && !pick_top5.contains(&113),
            "expected niche heroes out of First Pick top 5, got {pick_top5:?}"
        );

        // Verify a late Radiant 5th Pick (Step 23 of 24) against generic meta opponents does not
        // sweep the top 5 with cheese picks (Meepo/Brood/Arc/Visage) due to cross-table leakage.
        let late_pools = BpPoolState::default();
        late_pools
            .create([false, false, false, false, false, false, true, true])
            .unwrap();
        for (pos, &hero_id) in [44, 14, 31, 57].iter().enumerate() {
            late_pools.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [18, 121, 97, 87].iter().enumerate() {
            late_pools.select_hero(hero_id, "dire", pos).unwrap();
        }
        for &ban_id in &[1, 2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 15, 16] {
            late_pools.ban_hero(ban_id).unwrap();
        }
        let late_report = run_prepared_search(prepare_search(&late_pools, config).unwrap()).unwrap();
        let late_top5: Vec<i32> = late_report.choices.iter().take(5).map(|c| c.hero_id).collect();
        let cheese_in_late_top5 = late_top5
            .iter()
            .filter(|id| [82, 61, 113, 92].contains(id))
            .count();
        assert!(
            cheese_in_late_top5 <= 1,
            "expected niche cheese heroes not to sweep Step 23 top 5, got {late_top5:?}"
        );
    }

    #[test]
    fn mcts_ban_targets_enemy_player_signature_and_pick_uses_bound_role() {
        use crate::service::player::OneHeroInPool;

        let rank_bucket = [false, false, false, false, false, false, true, true];
        let baseline_pools = BpPoolState::default();
        baseline_pools.create(rank_bucket).unwrap();

        let signature_pools = BpPoolState::default();
        signature_pools.create(rank_bucket).unwrap();

        // Bind a Dire Pos 1 specialist on Spectre (67) with 200 games and 70% win rate.
        let dire_carry_pool = vec![OneHeroInPool {
            hero_id: 67, // Spectre
            last_played: 1_700_000_000,
            games: 200,
            win: 140,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        signature_pools
            .set_player(Some(0), 9001, &dire_carry_pool, "dire", Some(1))
            .unwrap();

        let config = MctsConfig {
            iterations: 500,
            ..MctsConfig::default()
        };
        let baseline_ban =
            run_prepared_search(prepare_search(&baseline_pools, config).unwrap()).unwrap();
        let targeted_ban =
            run_prepared_search(prepare_search(&signature_pools, config).unwrap()).unwrap();

        let base_spectre_ban = baseline_ban
            .choices
            .iter()
            .find(|c| c.hero_id == 67)
            .unwrap();
        let targeted_spectre_ban = targeted_ban
            .choices
            .iter()
            .find(|c| c.hero_id == 67)
            .unwrap();
        assert!(
            targeted_spectre_ban.local_utility > base_spectre_ban.local_utility + 0.015,
            "expected Radiant Ban local utility for Dire's signature Spectre(67) to rise sharply ({} -> {})",
            base_spectre_ban.local_utility,
            targeted_spectre_ban.local_utility
        );

        // Bind ONE Radiant Pos 4 player (manual role = 4) who excels on Tusk (100) and struggles on Pudge (14).
        let pick_pools = BpPoolState::default();
        pick_pools.create(rank_bucket).unwrap();
        for ban_id in [1, 2, 3, 4, 5, 6, 8] {
            pick_pools.ban_hero(ban_id).unwrap();
        }
        let radiant_pos4_pool = vec![
            OneHeroInPool {
                hero_id: 100, // Tusk (Pos 4)
                last_played: 1_700_000_000,
                games: 180,
                win: 126, // 70%
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
            OneHeroInPool {
                hero_id: 14, // Pudge (Pos 4)
                last_played: 1_700_000_000,
                games: 180,
                win: 54, // 30%
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
        ];
        pick_pools
            .set_player(Some(1), 9002, &radiant_pos4_pool, "radiant", Some(4))
            .unwrap();

        let baseline_pick =
            run_prepared_search(prepare_search(&baseline_pools, config).unwrap()).unwrap();
        // Step 7 is Radiant Pick after 7 bans in standard CM sequence.
        let pick_report = run_prepared_search(prepare_search(&pick_pools, config).unwrap()).unwrap();
        let tusk = pick_report.choices.iter().find(|c| c.hero_id == 100).unwrap();
        let pudge = pick_report.choices.iter().find(|c| c.hero_id == 14).unwrap();
        let base_spectre = baseline_pick
            .choices
            .iter()
            .find(|c| c.hero_id == 67)
            .unwrap();
        let pick_spectre = pick_report
            .choices
            .iter()
            .find(|c| c.hero_id == 67)
            .unwrap();

        assert!(
            tusk.local_utility > pudge.local_utility,
            "expected Tusk ({}) to outscore Pudge ({}) for bound Pos 4 player",
            tusk.local_utility,
            pudge.local_utility
        );
        // Unrelated Pos 1 carry Spectre must not absorb Pos 4 player's self statistics.
        assert!(
            (pick_spectre.base_utility - base_spectre.base_utility).abs() < 1e-12,
            "expected unrelated Pos 1 Spectre utility unchanged by Pos 4 player"
        );
    }

    #[test]
    fn mcts_completes_missing_role_instead_of_stacking_duplicate_roles() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let config = MctsConfig::default();

        // Missing Pos 1 (Radiant already has Puck Pos 2, Axe Pos 3, Nyx Pos 4, Dazzle Pos 5).
        let need_carry = BpPoolState::default();
        need_carry.create(rank_bucket).unwrap();
        for (pos, &hero_id) in [13, 2, 88, 50].iter().enumerate() {
            need_carry.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [17, 96, 86, 5].iter().enumerate() {
            need_carry.select_hero(hero_id, "dire", pos).unwrap();
        }
        for &ban_id in &[3, 7, 14, 16, 20, 22, 23, 25, 26, 27, 28, 29, 30, 31] {
            need_carry.ban_hero(ban_id).unwrap();
        }
        let carry_report = run_prepared_search(prepare_search(&need_carry, config).unwrap()).unwrap();
        let top_carry = carry_report.choices[0].hero_id;
        need_carry.select_hero(top_carry, "radiant", 4).unwrap();
        let carry_positions = need_carry
            .snapshot()
            .unwrap()
            .assign_lineup_positions("radiant")
            .unwrap()
            .positions;
        assert_eq!(
            carry_positions[0],
            Some(top_carry),
            "expected MCTS to fill missing Pos 1 carry, got top_hero={top_carry}, assignment={carry_positions:?}"
        );

        // Missing Pos 5 (Radiant already has AM Pos 1, Puck Pos 2, Axe Pos 3, Nyx Pos 4).
        let need_sup5 = BpPoolState::default();
        need_sup5.create(rank_bucket).unwrap();
        for (pos, &hero_id) in [1, 13, 2, 88].iter().enumerate() {
            need_sup5.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [44, 17, 96, 86].iter().enumerate() {
            need_sup5.select_hero(hero_id, "dire", pos).unwrap();
        }
        for &ban_id in &[3, 7, 9, 14, 15, 16, 19, 21, 22, 23, 25, 29, 34, 35] {
            need_sup5.ban_hero(ban_id).unwrap();
        }
        let sup5_report = run_prepared_search(prepare_search(&need_sup5, config).unwrap()).unwrap();
        let top_sup5 = sup5_report.choices[0].hero_id;
        need_sup5.select_hero(top_sup5, "radiant", 4).unwrap();
        let sup5_positions = need_sup5
            .snapshot()
            .unwrap()
            .assign_lineup_positions("radiant")
            .unwrap()
            .positions;
        assert_eq!(
            sup5_positions[4],
            Some(top_sup5),
            "expected MCTS to fill missing Pos 5 support, got top_hero={top_sup5}, assignment={sup5_positions:?}"
        );
    }

    #[test]
    fn undo_choice_reverts_ban_pick_and_terminal_step_without_losing_players() {
        use crate::service::player::OneHeroInPool;

        let rank_bucket = [false, false, false, false, false, false, true, true];
        let pools = BpPoolState::default();
        pools.create(rank_bucket).unwrap();

        // Empty draft cannot undo.
        assert!(undo_choice(&pools).is_err());

        // Bind a Radiant player to ensure undoing choices preserves player preferences.
        let player_pool = vec![OneHeroInPool {
            hero_id: 1,
            last_played: 1_700_000_000,
            games: 120,
            win: 78,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        pools
            .set_player(Some(0), 7001, &player_pool, "radiant", Some(1))
            .unwrap();

        // Steps 1..=7 are bans, Step 8 is Radiant Pick, Step 9..=10 are Dire Picks in standard CM.
        for ban_id in [3, 4, 5, 6, 7, 9, 10] {
            apply_choice(&pools, ban_id).unwrap();
        }
        let before_pick = draft_status(&pools).unwrap();
        assert_eq!(before_pick.step, 7);
        assert_eq!(before_pick.current_team.as_deref(), Some("radiant"));
        assert_eq!(before_pick.current_action.as_deref(), Some("pick"));

        // Ban undo: revert the 7th ban and restore exact ban step.
        let reverted_ban = undo_choice(&pools).unwrap();
        assert_eq!(reverted_ban.step, 6);
        assert_eq!(reverted_ban.current_action.as_deref(), Some("ban"));
        assert_eq!(reverted_ban.radiant_bans.len() + reverted_ban.dire_bans.len(), 6);
        apply_choice(&pools, 10).unwrap();

        // Pick Radiant (Anti-Mage 1), then Dire (Axe 2), capture evaluation before Dire Pick.
        let after_radiant = apply_choice(&pools, 1).unwrap();
        let eval_after_radiant = evaluate_draft(&pools, None).unwrap();
        assert_eq!(after_radiant.step, 8);
        assert_eq!(after_radiant.radiant, vec![1]);

        let after_dire = apply_choice(&pools, 2).unwrap();
        assert_eq!(after_dire.step, 9);
        assert_eq!(after_dire.dire, vec![2]);

        // Undo Dire Pick -> exact status and evaluation match `after_radiant`.
        let reverted_dire = undo_choice(&pools).unwrap();
        let eval_reverted_dire = evaluate_draft(&pools, None).unwrap();
        assert_eq!(reverted_dire.step, after_radiant.step);
        assert_eq!(reverted_dire.dire, Vec::<i32>::new());
        assert_eq!(reverted_dire.radiant, after_radiant.radiant);
        assert_eq!(
            reverted_dire.current_team,
            after_radiant.current_team
        );
        assert!((eval_reverted_dire.advantage - eval_after_radiant.advantage).abs() < 1e-12);
        assert!(eval_reverted_dire.radiant.player_utility > 0.0);

        // Complete the full 24-step draft, then undo step 24 from terminal state.
        let remaining_heroes = [11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 25, 26, 27, 28];
        for &hero_id in &remaining_heroes {
            apply_choice(&pools, hero_id).unwrap();
        }
        let completed = draft_status(&pools).unwrap();
        assert!(completed.complete);
        assert_eq!(completed.step, 24);
        assert!(pools.snapshot().unwrap().lineup_ids("radiant").unwrap().len() == 5);
        assert!(pools.snapshot().unwrap().lineup_ids("dire").unwrap().len() == 5);

        let reverted_terminal = undo_choice(&pools).unwrap();
        assert!(!reverted_terminal.complete);
        assert_eq!(reverted_terminal.step, 23);
        assert_eq!(
            reverted_terminal.radiant.len() + reverted_terminal.dire.len(),
            9
        );

        // Re-apply an alternative final hero at step 24 cleanly.
        let recompleted = apply_choice(&pools, 29).unwrap();
        assert!(recompleted.complete);
        assert_eq!(recompleted.step, 24);
    }
}
