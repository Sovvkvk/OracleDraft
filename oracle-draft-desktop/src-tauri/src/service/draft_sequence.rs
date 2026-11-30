use std::sync::Arc;

pub(crate) const DRAFT_LENGTH: usize = 24;
pub(crate) const MAX_PICKS_PER_TEAM: usize = 5;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Team {
    Radiant,
    Dire,
}

impl Team {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Radiant => "radiant",
            Self::Dire => "dire",
        }
    }

    pub(crate) fn opponent(self) -> Self {
        match self {
            Self::Radiant => Self::Dire,
            Self::Dire => Self::Radiant,
        }
    }

    pub(crate) fn radiant_sign(self) -> f64 {
        match self {
            Self::Radiant => 1.0,
            Self::Dire => -1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Pick(Team),
    Ban(Team),
}

impl Operation {
    pub(crate) fn team(self) -> Team {
        match self {
            Self::Pick(team) | Self::Ban(team) => team,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DraftSequence {
    operations: Arc<[Operation]>,
}

impl DraftSequence {
    pub(crate) fn generate(operations: Vec<Operation>) -> Result<Self, String> {
        if operations.len() != DRAFT_LENGTH {
            return Err(format!(
                "Draft sequence must contain exactly {DRAFT_LENGTH} operations; found {}.",
                operations.len()
            ));
        }

        let radiant_picks = operations
            .iter()
            .filter(|operation| matches!(operation, Operation::Pick(Team::Radiant)))
            .count();
        let dire_picks = operations
            .iter()
            .filter(|operation| matches!(operation, Operation::Pick(Team::Dire)))
            .count();

        if radiant_picks > MAX_PICKS_PER_TEAM {
            return Err(format!(
                "Radiant may pick at most {MAX_PICKS_PER_TEAM} times; found {radiant_picks}."
            ));
        }
        if dire_picks > MAX_PICKS_PER_TEAM {
            return Err(format!(
                "Dire may pick at most {MAX_PICKS_PER_TEAM} times; found {dire_picks}."
            ));
        }

        Ok(Self {
            operations: Arc::from(operations),
        })
    }

    pub(crate) fn standard_cm() -> Self {
        Self::generate(vec![
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Dire),
            Operation::Ban(Team::Dire),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Dire),
            Operation::Ban(Team::Dire),
            Operation::Pick(Team::Radiant),
            Operation::Pick(Team::Dire),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Dire),
            Operation::Pick(Team::Dire),
            Operation::Pick(Team::Radiant),
            Operation::Pick(Team::Radiant),
            Operation::Pick(Team::Dire),
            Operation::Pick(Team::Dire),
            Operation::Pick(Team::Radiant),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Dire),
            Operation::Ban(Team::Radiant),
            Operation::Ban(Team::Dire),
            Operation::Pick(Team::Radiant),
            Operation::Pick(Team::Dire),
        ])
        .expect("the built-in Captain's Mode sequence must be valid")
    }

    pub(crate) fn len(&self) -> usize {
        self.operations.len()
    }

    pub(crate) fn get(&self, step: usize) -> Option<Operation> {
        self.operations.get(step).copied()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Operation> {
        self.operations.iter()
    }

    pub(crate) fn expected_counts_before(&self, step: usize) -> (usize, usize, usize) {
        self.operations[..step.min(self.len())].iter().fold(
            (0, 0, 0),
            |(radiant, dire, bans), operation| match operation {
                Operation::Pick(Team::Radiant) => (radiant + 1, dire, bans),
                Operation::Pick(Team::Dire) => (radiant, dire + 1, bans),
                Operation::Ban(_) => (radiant, dire, bans + 1),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_sequence_requires_exactly_24_steps() {
        let too_short = vec![Operation::Ban(Team::Radiant); DRAFT_LENGTH - 1];
        assert!(DraftSequence::generate(too_short).is_err());
    }

    #[test]
    fn generated_sequence_rejects_more_than_five_picks_per_team() {
        let mut operations = vec![Operation::Ban(Team::Dire); DRAFT_LENGTH];
        for operation in operations.iter_mut().take(MAX_PICKS_PER_TEAM + 1) {
            *operation = Operation::Pick(Team::Radiant);
        }

        assert!(DraftSequence::generate(operations).is_err());
    }

    #[test]
    fn generated_sequence_accepts_custom_valid_order() {
        let mut operations = vec![Operation::Ban(Team::Radiant); DRAFT_LENGTH];
        operations[0] = Operation::Pick(Team::Dire);
        operations[23] = Operation::Pick(Team::Radiant);

        let sequence = DraftSequence::generate(operations).unwrap();
        assert_eq!(sequence.get(0), Some(Operation::Pick(Team::Dire)));
        assert_eq!(sequence.get(23), Some(Operation::Pick(Team::Radiant)));
    }

    #[test]
    fn standard_cm_sequence_has_five_picks_per_team() {
        let sequence = DraftSequence::standard_cm();
        assert_eq!(sequence.expected_counts_before(sequence.len()), (5, 5, 14));
    }
}
