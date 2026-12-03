use std::{collections::BTreeMap, sync::Arc};

use crate::features::{FeatureId, FeatureRole};

mod cache;
pub mod parse;
use cache::ScoreCache;

const HIDDEN_UNITS: usize = 2;
const MAX_FEATURE_WEIGHTS: usize = 256;
pub const PROBABILITY_SCALE: u32 = 1_000_000;
const EMPTY_FEATURE_WEIGHT: FeatureWeight = FeatureWeight {
    feature: FeatureId(0),
    weights: [0; HIDDEN_UNITS],
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FeatureWeight {
    feature: FeatureId,
    weights: [i32; HIDDEN_UNITS],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NnueScorer {
    cache: Box<ScoreCache>,
    deep_model: Option<parse::DeepModel>,
    deep_feature_weights: Option<Arc<ProjectedWeights>>,
    hidden_bias: [i32; HIDDEN_UNITS],
    feature_weights: Box<[FeatureWeight; MAX_FEATURE_WEIGHTS]>,
    feature_count: usize,
    output_weights: [i32; HIDDEN_UNITS],
    output_bias: i32,
    output_shift: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NnueAccumulator {
    hidden: [i32; HIDDEN_UNITS],
    layer1: Vec<i64>,
}

impl Default for NnueScorer {
    fn default() -> Self {
        let mut scorer = Self::empty();
        // The fixture intentionally gives a stable child-position feature a positive signal.
        scorer.add_feature(FeatureId(10_691), [64, 32]);
        scorer.add_feature(FeatureId(0), [128, -128]);
        scorer.add_feature(FeatureId(1), [-128, 128]);
        // FeatureId(20_061) is a stable hand-count feature used by the fixture.
        scorer.add_feature(FeatureId(20_061), [64, 32]);
        scorer
    }
}

impl NnueScorer {
    fn empty() -> Self {
        Self {
            cache: Box::new(ScoreCache::new(0)),
            deep_model: None,
            deep_feature_weights: None,
            hidden_bias: [0, 0],
            feature_weights: Box::new([EMPTY_FEATURE_WEIGHT; MAX_FEATURE_WEIGHTS]),
            feature_count: 0,
            output_weights: [2, 1],
            output_bias: 0,
            output_shift: 7,
        }
    }

    fn add_feature(&mut self, feature: FeatureId, weights: [i32; HIDDEN_UNITS]) {
        self.feature_weights[self.feature_count] = FeatureWeight { feature, weights };
        self.feature_count += 1;
    }

    /// Loads the versioned text format emitted by `nnue_training learn`.
    pub fn from_model(text: &str) -> Result<Self, String> {
        let deep_model = parse::parse_deep_model(text)?;
        let deep_feature_weights = project_feature_weights(&deep_model);
        Ok(Self {
            cache: Box::new(ScoreCache::new(1 << 16)),
            deep_model: Some(deep_model),
            deep_feature_weights: Some(Arc::new(deep_feature_weights)),
            ..Self::empty()
        })
    }

    /// Sets the number of four-entry cache buckets; zero disables caching.
    /// Changing the size discards cached scores. Nonzero sizes must be powers of two >= 2.
    pub fn set_cache_size(&mut self, size: usize) {
        *self.cache = ScoreCache::new(size);
    }

    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    pub(crate) fn cached_score(
        &self,
        key: u64,
        role: FeatureRole,
        compute: impl FnOnce() -> i32,
    ) -> i32 {
        self.cache.score(key, role, compute)
    }

    pub fn score(&self, features: &[FeatureId]) -> i32 {
        let accumulator = self.accumulator(features);
        self.score_accumulator(&accumulator)
    }

    pub fn accumulator(&self, features: &[FeatureId]) -> NnueAccumulator {
        let mut accumulator = NnueAccumulator {
            hidden: self.hidden_bias,
            layer1: self.deep_model.as_ref().map_or_else(Vec::new, |model| {
                model
                    .layer1_bias
                    .iter()
                    .map(|&bias| i64::from(bias))
                    .collect()
            }),
        };
        for &feature in features {
            self.apply_feature(&mut accumulator, feature, 1);
        }
        accumulator
    }

    pub fn score_accumulator(&self, accumulator: &NnueAccumulator) -> i32 {
        if let Some(model) = &self.deep_model {
            return score_deep_layer1(model, &accumulator.layer1);
        }
        score_fixture_hidden(
            accumulator.hidden,
            self.output_weights,
            self.output_bias,
            self.output_shift,
        )
    }

    pub fn score_accumulator_delta(
        &self,
        accumulator: &NnueAccumulator,
        removed: &[FeatureId],
        added: &[FeatureId],
    ) -> i32 {
        if let Some(model) = &self.deep_model {
            let mut layer1 = accumulator.layer1.clone();
            for &feature in removed {
                self.apply_deep_feature_delta(&mut layer1, feature, -1);
            }
            for &feature in added {
                self.apply_deep_feature_delta(&mut layer1, feature, 1);
            }
            return score_deep_layer1(model, &layer1);
        }

        let mut hidden = accumulator.hidden;
        for &feature in removed {
            self.apply_fixture_feature_delta(&mut hidden, feature, -1);
        }
        for &feature in added {
            self.apply_fixture_feature_delta(&mut hidden, feature, 1);
        }
        score_fixture_hidden(
            hidden,
            self.output_weights,
            self.output_bias,
            self.output_shift,
        )
    }

    fn apply_feature(&self, accumulator: &mut NnueAccumulator, feature: FeatureId, sign: i32) {
        if self.deep_model.is_some() {
            self.apply_deep_feature_delta(&mut accumulator.layer1, feature, sign);
        } else {
            self.apply_fixture_feature_delta(&mut accumulator.hidden, feature, sign);
        }
    }

    fn apply_deep_feature_delta(&self, layer1: &mut [i64], feature: FeatureId, sign: i32) {
        if let Some(weights) = self
            .deep_feature_weights
            .as_ref()
            .and_then(|weights| weights.get(feature.0))
        {
            for (value, weight) in layer1.iter_mut().zip(weights) {
                *value += i64::from(sign) * *weight;
            }
        }
    }

    fn apply_fixture_feature_delta(
        &self,
        hidden: &mut [i32; HIDDEN_UNITS],
        feature: FeatureId,
        sign: i32,
    ) {
        if let Some(weight) = self.feature_weights[..self.feature_count]
            .iter()
            .find(|weight| weight.feature == feature)
        {
            for (value, weight) in hidden.iter_mut().zip(weight.weights) {
                *value += sign * weight;
            }
        }
    }

    /// Returns sigmoid(score) scaled to the integer range 0..=1_000_000.
    pub fn probability(&self, features: &[FeatureId]) -> u32 {
        let logit_scale = self
            .deep_model
            .as_ref()
            .map_or(parse::DEFAULT_LOGIT_SCALE, |model| model.logit_scale);
        let logit = f64::from(self.score(features)) / f64::from(logit_scale);
        let probability = if logit >= 0.0 {
            1.0 / (1.0 + (-logit).exp())
        } else {
            let exp = logit.exp();
            exp / (1.0 + exp)
        };
        (probability * f64::from(PROBABILITY_SCALE)).round() as u32
    }
}

fn score_deep_layer1(model: &parse::DeepModel, layer1: &[i64]) -> i32 {
    let activated: Vec<_> = layer1.iter().map(|value| (*value).max(0)).collect();
    let hidden1 = dense_relu(
        &activated,
        &model.layer2_weights,
        &model.layer2_bias,
        parse::DEEP_HIDDEN_1,
    );
    let output = i64::from(model.output_bias)
        + hidden1
            .iter()
            .zip(&model.output_weights)
            .map(|(value, weight)| value * i64::from(*weight))
            .sum::<i64>();
    clamp_i64_to_i32(output >> model.output_shift)
}

fn dense_relu(input: &[i64], weights: &[i32], bias: &[i32], input_width: usize) -> Vec<i64> {
    bias.iter()
        .enumerate()
        .map(|(row, bias)| {
            let start = row * input_width;
            let sum = i64::from(*bias)
                + input
                    .iter()
                    .zip(&weights[start..start + input_width])
                    .map(|(value, weight)| *value * i64::from(*weight))
                    .sum::<i64>();
            sum.max(0)
        })
        .collect()
}

// All current board and hand IDs fit in 15 bits. Models can also contain
// arbitrary u32 IDs, so bound the direct index independently of model input.
const DIRECT_LIMIT: usize = 1 << 15;
type Projection = [i64; parse::DEEP_HIDDEN_1];

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProjectedWeights {
    direct: Vec<Option<Box<Projection>>>,
    sparse: BTreeMap<u32, Box<Projection>>,
}

impl ProjectedWeights {
    fn get(&self, id: u32) -> Option<&Projection> {
        if (id as usize) < DIRECT_LIMIT {
            self.direct.get(id as usize)?.as_deref()
        } else {
            self.sparse.get(&id).map(Box::as_ref)
        }
    }
}

fn project_feature_weights(model: &parse::DeepModel) -> ProjectedWeights {
    let mut direct = Vec::new();
    let mut sparse = BTreeMap::new();
    for (&feature, input_weights) in &model.input_weights {
        let projected = Box::new(std::array::from_fn(|row| {
            let start = row * parse::DEEP_INPUTS;
            input_weights
                .iter()
                .zip(&model.layer1_weights[start..start + parse::DEEP_INPUTS])
                .map(|(input_weight, layer_weight)| {
                    i64::from(*input_weight) * i64::from(*layer_weight)
                })
                .sum()
        }));
        let index = feature as usize;
        if index < DIRECT_LIMIT {
            // BTreeMap iterates in ascending feature order.
            direct.resize_with(index, || None);
            direct.push(Some(projected));
        } else {
            sparse.insert(feature, projected);
        }
    }
    ProjectedWeights { direct, sparse }
}

fn score_fixture_hidden(
    hidden: [i32; HIDDEN_UNITS],
    output_weights: [i32; HIDDEN_UNITS],
    output_bias: i32,
    output_shift: u32,
) -> i32 {
    let output = hidden
        .into_iter()
        .zip(output_weights)
        .map(|(value, weight)| value.max(0) * weight)
        .sum::<i32>()
        + output_bias;
    output >> output_shift
}

fn clamp_i64_to_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_weights_preserve_gaps_and_large_feature_ids() {
        let mut model = parse::DeepModel::empty();
        let limit = DIRECT_LIMIT as u32;
        for (id, weight) in [(0, 1), (limit - 1, 2), (limit, 3), (u32::MAX, 4)] {
            let mut inputs = vec![0; parse::DEEP_INPUTS];
            inputs[0] = weight;
            model.input_weights.insert(id, inputs);
        }
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        let base = scorer.score(&[]);
        for (id, delta) in [
            (0, 1),
            (1, 0),
            (limit - 1, 2),
            (limit, 3),
            (limit + 1, 0),
            (u32::MAX, 4),
        ] {
            assert_eq!(scorer.score(&[FeatureId(id)]), base + delta);
        }
    }

    #[test]
    fn deep_inference_applies_relu_before_second_layer() {
        let mut model = parse::DeepModel::empty();
        model.layer1_bias.fill(0);
        model.layer1_bias[0] = -3;
        model.layer2_weights.fill(0);
        model.layer2_weights[0] = -2;
        model.layer2_bias.fill(0);
        model.layer2_bias[0] = 1;
        model.output_weights.fill(0);
        model.output_weights[0] = 1;
        let mut weights = vec![0; parse::DEEP_INPUTS];
        weights[0] = 4;
        model.input_weights.insert(100, weights);
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();

        // ReLU(-3) = 0, so the second layer receives 0, not -3.
        assert_eq!(scorer.score(&[]), 1);
        assert_eq!(scorer.score(&[FeatureId(100)]), 0);
        let accumulator = scorer.accumulator(&[FeatureId(100)]);
        assert_eq!(
            scorer.score_accumulator_delta(&accumulator, &[FeatureId(100)], &[]),
            1
        );
    }

    #[test]
    fn fixture_inference_is_deterministic() {
        let scorer = NnueScorer::default();
        let features = [FeatureId(0), FeatureId(10_691)];

        assert_eq!(scorer.score(&features), scorer.score(&features));
    }

    #[test]
    fn fixture_inference_rewards_child_position_feature() {
        let scorer = NnueScorer::default();

        assert!(scorer.score(&[FeatureId(10_691)]) > scorer.score(&[]));
    }

    #[test]
    fn fixture_inference_rewards_hand_feature() {
        let scorer = NnueScorer::default();

        assert!(scorer.score(&[FeatureId(20_061)]) > scorer.score(&[]));
    }

    #[test]
    fn learned_model_round_trips_into_runtime() {
        let model = parse::DeepModel::empty().to_text();
        let scorer = NnueScorer::from_model(&model).unwrap();

        assert_eq!(scorer.score(&[FeatureId(10_691)]), 64);
    }

    #[test]
    fn model_requires_all_runtime_fields() {
        let model = "NNUE-FIXTURE 1\nhidden_units 512 32 32\n";

        assert_eq!(
            NnueScorer::from_model(model),
            Err("model is missing required fields".to_owned())
        );
    }

    #[test]
    fn model_rejects_incompatible_features() {
        let text = parse::DeepModel::empty().to_text();
        let field = format!("feature_version {}\n", crate::features::FEATURE_VERSION);
        assert!(NnueScorer::from_model(&text.replace(&field, ""))
            .unwrap_err()
            .contains("missing feature_version"));
        for version in 1..crate::features::FEATURE_VERSION {
            assert!(NnueScorer::from_model(
                &text.replace(&field, &format!("feature_version {version}\n"))
            )
            .unwrap_err()
            .contains("unsupported feature_version"));
        }
        assert!(
            NnueScorer::from_model(&text.replace(&field, &format!("{field}{field}")))
                .unwrap_err()
                .contains("duplicate feature_version")
        );
    }

    #[test]
    fn model_rejects_unsafe_output_shift() {
        let mut model = parse::DeepModel::empty().to_text();
        model = model.replace("output_shift 0", "output_shift 32");

        assert_eq!(
            NnueScorer::from_model(&model),
            Err("output_shift must be less than 32".to_owned())
        );
    }

    #[test]
    fn fixture_inference_uses_role_features() {
        let scorer = NnueScorer::default();

        assert_ne!(scorer.score(&[FeatureId(0)]), scorer.score(&[FeatureId(1)]));
    }

    #[test]
    fn probability_is_monotonic_and_scaled() {
        let scorer = NnueScorer::default();

        assert_eq!(scorer.probability(&[]), 500_000);
        assert!(scorer.probability(&[FeatureId(10_691)]) > scorer.probability(&[]));
        assert!(scorer.probability(&[FeatureId(10_691)]) <= PROBABILITY_SCALE);
    }

    #[test]
    fn deep_model_round_trips_into_runtime() {
        let mut model = parse::DeepModel::empty();
        model
            .input_weights
            .insert(10_691, vec![1; parse::DEEP_INPUTS]);
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();

        assert!(scorer.score(&[FeatureId(10_691)]) > scorer.score(&[]));
    }

    #[test]
    fn incremental_fixture_score_matches_child_score() {
        let scorer = NnueScorer::default();
        let parent = [FeatureId(0), FeatureId(10), FeatureId(20_061)];
        let child = [FeatureId(1), FeatureId(10_691), FeatureId(20_061)];
        let accumulator = scorer.accumulator(&parent);

        assert_eq!(
            scorer.score_accumulator_delta(
                &accumulator,
                &[FeatureId(0), FeatureId(10)],
                &[FeatureId(1), FeatureId(10_691)],
            ),
            scorer.score(&child)
        );
    }

    #[test]
    fn incremental_deep_score_matches_child_score() {
        let mut model = parse::DeepModel::empty();
        model.input_weights.insert(0, vec![1; parse::DEEP_INPUTS]);
        model.input_weights.insert(1, vec![-1; parse::DEEP_INPUTS]);
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        let parent = [FeatureId(0)];
        let child = [FeatureId(1)];
        let accumulator = scorer.accumulator(&parent);

        assert_eq!(
            scorer.score_accumulator_delta(&accumulator, &[FeatureId(0)], &[FeatureId(1)]),
            scorer.score(&child)
        );
    }
}
