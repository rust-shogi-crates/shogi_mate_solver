use std::{collections::BTreeMap, env, fs, io::Write, process};

use mate_solver::{
    features::{FeatureRole, position_features},
    nnue::parse::{DEEP_HIDDEN_1, DEEP_HIDDEN_2, DEEP_INPUTS, DeepModel, parse_deep_model},
    position_wrapper::PositionWrapper,
};
use serde::{Deserialize, Serialize};
use shogi_core::PartialPosition;
use shogi_usi_parser::FromUsi;

// Relative learning rates; --learning-rate applies a common multiplier.
const INPUT_LEARNING_RATE: f64 = 10.0;
const HIDDEN_LEARNING_RATE: f64 = 1.0;
const OUTPUT_LEARNING_RATE: f64 = 1.0;
// A small class-weight correction is enough; 1_000 made positive examples
// dominate the objective and drove every exported probability to saturation.
const POSITIVE_LABEL_WEIGHT: f64 = 2.0;
const EXPORT_SCALE: f64 = 32.0;

#[derive(Serialize, Deserialize)]
struct TrainingExample {
    id: String,
    source_id: String,
    sfen: String,
    role: String,
    label: u8,
    transform: String,
    ply_offset: usize,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    search_positions: Option<u64>,
}

fn main() {
    if let Err(message) = run() {
        eprintln!("error: {message}");
        process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let mut model_path = None;
    let mut examples_path = None;
    let mut output_path = None;
    let mut test_examples_path = None;
    let mut limit = None;
    let mut epochs = None;
    let mut checkpoint_dir = None;
    let mut learning_rate = 0.01;
    let mut sibling_ranking = false;
    let mut cost_ranking = false;
    let mut ranking_only = false;

    while let Some(arg) = args.next() {
        if arg == "--ranking-only" {
            ranking_only = true;
        } else if arg == "--cost-ranking" {
            cost_ranking = true;
        } else if arg == "--sibling-ranking" {
            sibling_ranking = true;
        } else if let Some(value) = arg.strip_prefix("--checkpoint-dir=") {
            checkpoint_dir = Some(value.to_owned());
        } else if let Some(value) = arg.strip_prefix("--learning-rate=") {
            learning_rate = value.parse::<f64>().map_err(|e| e.to_string())?;
            if !learning_rate.is_finite() || learning_rate <= 0.0 {
                return Err("--learning-rate must be finite and positive".to_owned());
            }
        } else if let Some(value) = arg.strip_prefix("--model=") {
            model_path = Some(value.to_owned());
        } else if arg == "--model" {
            model_path = Some(next_arg(&mut args, "--model")?);
        } else if let Some(value) = arg.strip_prefix("--examples=") {
            examples_path = Some(value.to_owned());
        } else if arg == "--examples" {
            examples_path = Some(next_arg(&mut args, "--examples")?);
        } else if let Some(value) = arg.strip_prefix("--test-examples=") {
            test_examples_path = Some(value.to_owned());
        } else if arg == "--test-examples" {
            test_examples_path = Some(next_arg(&mut args, "--test-examples")?);
        } else if let Some(value) = arg.strip_prefix("--output=") {
            output_path = Some(value.to_owned());
        } else if arg == "--output" {
            output_path = Some(next_arg(&mut args, "--output")?);
        } else if let Some(value) = arg.strip_prefix("--limit=") {
            limit = Some(
                value
                    .parse::<usize>()
                    .map_err(|error| format!("invalid --limit: {error}"))?,
            );
        } else if let Some(value) = arg.strip_prefix("--epochs=") {
            epochs = Some(parse_positive(value, "--epochs")?);
        } else if arg == "--epochs" {
            epochs = Some(parse_positive(
                &next_arg(&mut args, "--epochs")?,
                "--epochs",
            )?);
        } else {
            return Err(format!("unknown argument: {arg}"));
        }
    }

    if ranking_only && !sibling_ranking && !cost_ranking {
        return Err("--ranking-only requires --sibling-ranking or --cost-ranking".to_owned());
    }
    let model_path = model_path.ok_or("missing --model")?;
    let examples_path = examples_path.ok_or("missing --examples")?;
    let output_path = output_path.ok_or("missing --output")?;
    let model_text =
        fs::read_to_string(&model_path).map_err(|error| format!("read {model_path}: {error}"))?;
    let mut model = parse_deep_model(&model_text)?;
    let epochs = epochs.unwrap_or(10);
    let deep_examples = load_examples(&examples_path, limit)?;
    let test_examples = test_examples_path
        .as_deref()
        .map(|path| load_examples(path, limit))
        .transpose()?;

    if let Some(dir) = &checkpoint_dir {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if sibling_ranking && cost_ranking {
        return Err("choose only one of --sibling-ranking and --cost-ranking".to_owned());
    }
    let groups = if cost_ranking {
        load_cost_groups(&examples_path, limit)?
    } else if sibling_ranking {
        load_sibling_groups(&examples_path, limit)?
    } else {
        Vec::new()
    };
    train_deep_model_with_ranking(
        &mut model,
        &deep_examples,
        test_examples.as_deref(),
        epochs,
        learning_rate,
        checkpoint_dir.as_deref(),
        RankingOptions {
            groups: &groups,
            classification: !ranking_only,
        },
    )?;

    fs::write(&output_path, model.to_text())
        .map_err(|error| format!("write {output_path}: {error}"))
}

fn load_examples(path: &str, limit: Option<usize>) -> Result<Vec<(Vec<u32>, f64)>, String> {
    let mut deep_examples = Vec::new();
    for line in fs::read_to_string(path)
        .map_err(|error| format!("read {path}: {error}"))?
        .lines()
    {
        if line.trim().is_empty() {
            continue;
        }
        if limit.is_some_and(|value| deep_examples.len() >= value) {
            break;
        }
        let example: TrainingExample =
            serde_json::from_str(line).map_err(|error| format!("parse example: {error}"))?;
        if example.label > 1 {
            return Err(format!("invalid label for {}", example.id));
        }
        let position = PartialPosition::from_usi(&format!("sfen {}", example.sfen))
            .map_err(|error| format!("invalid SFEN for {}: {error:?}", example.id))?;
        let role = match example.role.as_str() {
            "attacker" => FeatureRole::Attacker,
            "defender" => FeatureRole::Defender,
            other => return Err(format!("unknown role: {other}")),
        };
        let features = position_features(&PositionWrapper::new(position), role);
        deep_examples.push((
            features.into_iter().map(|feature| feature.0).collect(),
            f64::from(example.label),
        ));
    }
    if deep_examples.is_empty() {
        return Err(format!("no examples in {path}"));
    }
    Ok(deep_examples)
}

// One pair per mixed parent per epoch, avoiding quadratic weighting of wide nodes.
struct SiblingGroup {
    positive: Vec<usize>,
    negative: Vec<usize>,
}
fn load_sibling_groups(path: &str, limit: Option<usize>) -> Result<Vec<SiblingGroup>, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut groups = BTreeMap::<String, (String, String, SiblingGroup)>::new();
    for (index, line) in text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(limit.unwrap_or(usize::MAX))
        .enumerate()
    {
        let example: TrainingExample = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let parent = example
            .parent_id
            .ok_or("--sibling-ranking requires parent_id on every example")?;
        let entry = groups.entry(parent).or_insert_with(|| {
            (
                example.source_id.clone(),
                example.role.clone(),
                SiblingGroup {
                    positive: Vec::new(),
                    negative: Vec::new(),
                },
            )
        });
        if entry.0 != example.source_id || entry.1 != example.role {
            return Err("siblings must share source_id and role".to_owned());
        }
        if example.label == 1 {
            entry.2.positive.push(index);
        } else {
            entry.2.negative.push(index);
        }
    }
    let result: Vec<_> = groups
        .into_values()
        .map(|g| g.2)
        .filter(|g| !g.positive.is_empty() && !g.negative.is_empty())
        .collect();
    if result.is_empty() {
        return Err("no resolved mixed-label sibling groups".to_owned());
    }
    eprintln!("ranking_groups={}", result.len());
    Ok(result)
}

// Cost is a teacher-search proxy, only for independently resolved decisive children.
// Attacker OR: cheap mate first (higher score). Defender AND: cheap escape first
// (lower score). Do not prefer cheap children when ALL children must be searched.
fn cost_pair(children: &[(usize, u8, u64)], child_role: &str) -> Option<SiblingGroup> {
    let wanted_label = u8::from(child_role == "defender");
    let mut decisive: Vec<_> = children
        .iter()
        .filter(|(_, label, _)| *label == wanted_label)
        .collect();
    decisive.sort_by_key(|(index, _, nodes)| (*nodes, *index));
    let cheapest = decisive.first()?;
    let expensive = decisive.last()?;
    if cheapest.2 == 0 || expensive.2 < cheapest.2.saturating_mul(2) {
        return None;
    }
    let (high, low) = if child_role == "defender" {
        (cheapest.0, expensive.0)
    } else {
        (expensive.0, cheapest.0)
    };
    Some(SiblingGroup {
        positive: vec![high],
        negative: vec![low],
    })
}

fn load_cost_groups(path: &str, limit: Option<usize>) -> Result<Vec<SiblingGroup>, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut groups = BTreeMap::<String, Vec<(usize, TrainingExample)>>::new();
    for (index, line) in text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(limit.unwrap_or(usize::MAX))
        .enumerate()
    {
        let example: TrainingExample = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let parent = example
            .parent_id
            .clone()
            .ok_or("--cost-ranking requires parent_id")?;
        if example.search_positions.is_none_or(|n| n == 0) {
            return Err(
                "--cost-ranking requires positive search_positions from resolved searches"
                    .to_owned(),
            );
        }
        groups.entry(parent).or_default().push((index, example));
    }
    let mut pairs = Vec::new();
    for children in groups.values() {
        let first = &children[0].1;
        if children
            .iter()
            .any(|(_, c)| c.source_id != first.source_id || c.role != first.role)
        {
            return Err("siblings must share source_id and role".to_owned());
        }
        let costs: Vec<_> = children
            .iter()
            .map(|(index, c)| (*index, c.label, c.search_positions.unwrap()))
            .collect();
        if let Some(pair) = cost_pair(&costs, &first.role) {
            pairs.push(pair);
        }
    }
    if pairs.is_empty() {
        return Err(
            "no decisive same-label sibling pairs with at least 2x cost difference".to_owned(),
        );
    }
    eprintln!("cost_ranking_groups={}", pairs.len());
    Ok(pairs)
}

#[cfg(test)]
fn train_deep_model(
    model: &mut DeepModel,
    examples: &[(Vec<u32>, f64)],
    test_examples: Option<&[(Vec<u32>, f64)]>,
    epochs: usize,
    learning_rate: f64,
    checkpoint_dir: Option<&str>,
) -> Result<(), String> {
    train_deep_model_with_ranking(
        model,
        examples,
        test_examples,
        epochs,
        learning_rate,
        checkpoint_dir,
        RankingOptions {
            groups: &[],
            classification: true,
        },
    )
}

struct RankingOptions<'a> {
    groups: &'a [SiblingGroup],
    classification: bool,
}

fn train_deep_model_with_ranking(
    model: &mut DeepModel,
    examples: &[(Vec<u32>, f64)],
    test_examples: Option<&[(Vec<u32>, f64)]>,
    epochs: usize,
    learning_rate: f64,
    checkpoint_dir: Option<&str>,
    ranking: RankingOptions<'_>,
) -> Result<(), String> {
    let groups = ranking.groups;
    let logit_scale = f64::from(model.logit_scale);
    // ReLU is homogeneous: distribute the stored output shift across four matrices.
    let import_scale = 2.0_f64.powf(f64::from(model.output_shift) / 4.0);

    let mut input_weights = model
        .input_weights
        .iter()
        .map(|(&feature, weights)| {
            (
                feature,
                weights
                    .iter()
                    .map(|&weight| f64::from(weight) / import_scale)
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    for (features, _) in examples {
        for &feature in features {
            input_weights.entry(feature).or_insert_with(|| {
                let mut weights = vec![0.0; DEEP_INPUTS];
                weights[feature as usize % DEEP_INPUTS] = 0.1;
                weights
            });
        }
    }
    let mut layer1_weights = model
        .layer1_weights
        .iter()
        .map(|&weight| f64::from(weight) / import_scale)
        .collect::<Vec<_>>();
    let mut layer1_bias = model
        .layer1_bias
        .iter()
        .map(|&bias| f64::from(bias) / import_scale.powi(2))
        .collect::<Vec<_>>();
    let mut layer2_weights = model
        .layer2_weights
        .iter()
        .map(|&weight| f64::from(weight) / import_scale)
        .collect::<Vec<_>>();
    let mut layer2_bias = model
        .layer2_bias
        .iter()
        .map(|&bias| f64::from(bias) / import_scale.powi(3))
        .collect::<Vec<_>>();
    let mut output_weights = model
        .output_weights
        .iter()
        .map(|&weight| f64::from(weight) / import_scale)
        .collect::<Vec<_>>();
    let mut output_bias = f64::from(model.output_bias) / import_scale.powi(4);

    let mut order: Vec<_> = if ranking.classification {
        (0..examples.len()).collect()
    } else {
        Vec::new()
    };
    let mut random = 20261101_u64;
    for epoch in 1..=epochs {
        for i in (1..order.len()).rev() {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            order.swap(i, random as usize % (i + 1));
        }
        for &index in &order {
            let (features, label) = &examples[index];

            let mut input = vec![0.0; DEEP_INPUTS];
            for &feature in features {
                if let Some(weights) = input_weights.get(&feature) {
                    for (value, weight) in input.iter_mut().zip(weights) {
                        *value += weight;
                    }
                }
            }
            let input_active = vec![true; DEEP_INPUTS];
            let input_relu = input.clone();
            let (z1, a1) = forward_layer(
                &input_relu,
                &layer1_weights,
                &layer1_bias,
                DEEP_INPUTS,
                DEEP_HIDDEN_1,
            );
            let (z2, a2) = forward_layer(
                &a1,
                &layer2_weights,
                &layer2_bias,
                DEEP_HIDDEN_1,
                DEEP_HIDDEN_2,
            );
            let output = output_bias
                + a2.iter()
                    .zip(&output_weights)
                    .map(|(value, weight)| value * weight)
                    .sum::<f64>();
            let unclipped_logit = output / logit_scale;

            let prediction = sigmoid(unclipped_logit);
            let class_weight = if *label > 0.5 {
                POSITIVE_LABEL_WEIGHT
            } else {
                1.0
            };
            let delta_output = (prediction - label) * class_weight / logit_scale;

            let output_weights_before = output_weights.clone();
            for (weight, value) in output_weights.iter_mut().zip(&a2) {
                *weight -= learning_rate * OUTPUT_LEARNING_RATE * delta_output * value;
            }
            // Optimize the bias in logit units, independent of the score scale.
            output_bias -=
                learning_rate * OUTPUT_LEARNING_RATE * delta_output * logit_scale.powi(2);

            let delta2 = z2
                .iter()
                .enumerate()
                .map(|(unit, &value)| {
                    delta_output
                        * output_weights_before[unit]
                        * if value >= 0.0 { 1.0 } else { 0.0 }
                })
                .collect::<Vec<_>>();
            let mut delta1 = vec![0.0; DEEP_HIDDEN_1];
            let layer2_weights_before = layer2_weights.clone();
            for (unit, delta) in delta2.iter().enumerate() {
                for input_unit in 0..DEEP_HIDDEN_1 {
                    layer2_weights[unit * DEEP_HIDDEN_1 + input_unit] -=
                        learning_rate * HIDDEN_LEARNING_RATE * delta * a1[input_unit];
                    delta1[input_unit] +=
                        delta * layer2_weights_before[unit * DEEP_HIDDEN_1 + input_unit];
                }
                layer2_bias[unit] -= learning_rate * HIDDEN_LEARNING_RATE * delta;
            }
            let delta1 = delta1
                .into_iter()
                .enumerate()
                .map(|(unit, delta)| delta * if z1[unit] >= 0.0 { 1.0 } else { 0.0 })
                .collect::<Vec<_>>();
            let mut delta_input = vec![0.0; DEEP_INPUTS];
            let layer1_weights_before = layer1_weights.clone();
            for (unit, delta) in delta1.iter().enumerate() {
                for input_unit in 0..DEEP_INPUTS {
                    layer1_weights[unit * DEEP_INPUTS + input_unit] -=
                        learning_rate * HIDDEN_LEARNING_RATE * delta * input_relu[input_unit];
                    delta_input[input_unit] +=
                        delta * layer1_weights_before[unit * DEEP_INPUTS + input_unit];
                }
                layer1_bias[unit] -= learning_rate * HIDDEN_LEARNING_RATE * delta;
            }
            for &feature in features {
                if let Some(weights) = input_weights.get_mut(&feature) {
                    for (input_unit, weight) in weights.iter_mut().enumerate() {
                        *weight -= learning_rate
                            * INPUT_LEARNING_RATE
                            * delta_input[input_unit]
                            * if input_active[input_unit] { 1.0 } else { 0.0 };
                    }
                }
            }
        }
        let mut rank_loss = 0.0;
        for group in groups {
            let positive = &examples[group.positive[(epoch - 1) % group.positive.len()]].0;
            let negative = &examples[group.negative[(epoch - 1) % group.negative.len()]].0;
            let floating = FloatingModel {
                input_weights: &input_weights,
                layer1_weights: &layer1_weights,
                layer1_bias: &layer1_bias,
                layer2_weights: &layer2_weights,
                layer2_bias: &layer2_bias,
                output_weights: &output_weights,
                output_bias,
                logit_scale,
            };
            // Compute BOTH branches before updating any parameter. Each group
            // specifies higher/lower score targets; the loader accounts for role.
            let (positive_gradient, negative_gradient, loss) =
                floating.pair_gradients(positive, negative);
            rank_loss += loss;
            for (features, gradient) in
                [(positive, positive_gradient), (negative, negative_gradient)]
            {
                for &feature in features {
                    let weights = input_weights.get_mut(&feature).expect("training feature");
                    subtract_gradient(
                        weights,
                        &gradient.input,
                        learning_rate * INPUT_LEARNING_RATE,
                    );
                }
                subtract_gradient(
                    &mut layer1_weights,
                    &gradient.w1,
                    learning_rate * HIDDEN_LEARNING_RATE,
                );
                subtract_gradient(
                    &mut layer1_bias,
                    &gradient.b1,
                    learning_rate * HIDDEN_LEARNING_RATE,
                );
                subtract_gradient(
                    &mut layer2_weights,
                    &gradient.w2,
                    learning_rate * HIDDEN_LEARNING_RATE,
                );
                subtract_gradient(
                    &mut layer2_bias,
                    &gradient.b2,
                    learning_rate * HIDDEN_LEARNING_RATE,
                );
                subtract_gradient(
                    &mut output_weights,
                    &gradient.output,
                    learning_rate * OUTPUT_LEARNING_RATE,
                );
            }
            // The shared output bias cancels in the score difference.
        }
        if !groups.is_empty() {
            println!(
                "ranking epoch {epoch}/{epochs}: online_pair_loss={:.6} pairs={}",
                rank_loss / groups.len() as f64,
                groups.len()
            );
        }
        let floating_model = FloatingModel {
            input_weights: &input_weights,
            layer1_weights: &layer1_weights,
            layer1_bias: &layer1_bias,
            layer2_weights: &layer2_weights,
            layer2_bias: &layer2_bias,
            output_weights: &output_weights,
            output_bias,
            logit_scale,
        };
        *model = floating_model.export();
        if let Some(dir) = checkpoint_dir {
            let path = format!("{dir}/epoch{epoch:03}.nnue");
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut file| file.write_all(model.to_text().as_bytes()))
                .map_err(|e| format!("write {path}: {e}"))?;
        }
        let train_loss = floating_model.mean_loss(examples);

        if let Some(test_examples) = test_examples {
            let test_loss = floating_model.mean_loss(test_examples);
            println!("epoch {epoch}/{epochs}: train_loss={train_loss:.6} test_loss={test_loss:.6}");
        } else {
            println!("epoch {epoch}/{epochs}: loss={train_loss:.6}");
        }
    }

    Ok(())
}

struct Activations {
    input: Vec<f64>,
    z1: Vec<f64>,
    a1: Vec<f64>,
    z2: Vec<f64>,
    a2: Vec<f64>,
}
struct Gradient {
    input: Vec<f64>,
    w1: Vec<f64>,
    b1: Vec<f64>,
    w2: Vec<f64>,
    b2: Vec<f64>,
    output: Vec<f64>,
}
fn subtract_gradient(weights: &mut [f64], gradient: &[f64], rate: f64) {
    for (w, g) in weights.iter_mut().zip(gradient) {
        *w -= rate * g;
    }
}

struct FloatingModel<'a> {
    input_weights: &'a BTreeMap<u32, Vec<f64>>,
    layer1_weights: &'a [f64],
    layer1_bias: &'a [f64],
    layer2_weights: &'a [f64],
    layer2_bias: &'a [f64],
    output_weights: &'a [f64],
    output_bias: f64,
    logit_scale: f64,
}

impl FloatingModel<'_> {
    fn pair_gradients(&self, positive: &[u32], negative: &[u32]) -> (Gradient, Gradient, f64) {
        let p = self.activations(positive);
        let n = self.activations(negative);
        let difference =
            p.a2.iter()
                .zip(&n.a2)
                .zip(self.output_weights)
                .map(|((p, n), w)| (p - n) * w)
                .sum::<f64>()
                / self.logit_scale;
        let delta = (sigmoid(difference) - 1.0) / self.logit_scale;
        (
            self.gradient(&p, delta),
            self.gradient(&n, -delta),
            binary_loss(difference, 1.0),
        )
    }
    fn activations(&self, features: &[u32]) -> Activations {
        let mut input = vec![0.0; DEEP_INPUTS];
        for f in features {
            if let Some(w) = self.input_weights.get(f) {
                for (x, w) in input.iter_mut().zip(w) {
                    *x += w;
                }
            }
        }
        let (z1, a1) = forward_layer(
            &input,
            self.layer1_weights,
            self.layer1_bias,
            DEEP_INPUTS,
            DEEP_HIDDEN_1,
        );
        let (z2, a2) = forward_layer(
            &a1,
            self.layer2_weights,
            self.layer2_bias,
            DEEP_HIDDEN_1,
            DEEP_HIDDEN_2,
        );
        Activations {
            input,
            z1,
            a1,
            z2,
            a2,
        }
    }
    fn gradient(&self, a: &Activations, delta: f64) -> Gradient {
        let b2: Vec<_> =
            a.z2.iter()
                .zip(self.output_weights)
                .map(|(z, w)| if *z >= 0.0 { delta * w } else { 0.0 })
                .collect();
        let b1: Vec<_> = (0..DEEP_HIDDEN_1)
            .map(|i| {
                if a.z1[i] >= 0.0 {
                    (0..DEEP_HIDDEN_2)
                        .map(|j| b2[j] * self.layer2_weights[j * DEEP_HIDDEN_1 + i])
                        .sum()
                } else {
                    0.0
                }
            })
            .collect();
        let input = (0..DEEP_INPUTS)
            .map(|i| {
                (0..DEEP_HIDDEN_1)
                    .map(|j| b1[j] * self.layer1_weights[j * DEEP_INPUTS + i])
                    .sum()
            })
            .collect();
        let w1 = b1
            .iter()
            .flat_map(|d| a.input.iter().map(move |x| d * x))
            .collect();
        let w2 = b2
            .iter()
            .flat_map(|d| a.a1.iter().map(move |x| d * x))
            .collect();
        Gradient {
            input,
            w1,
            b1,
            w2,
            b2,
            output: a.a2.iter().map(|x| delta * x).collect(),
        }
    }

    fn export(&self) -> DeepModel {
        let quantize =
            |values: &[f64], scale: f64| values.iter().map(|v| round_weight(v * scale)).collect();
        DeepModel {
            input_weights: self
                .input_weights
                .iter()
                .map(|(&f, w)| (f, quantize(w, EXPORT_SCALE)))
                .collect(),
            layer1_weights: quantize(self.layer1_weights, EXPORT_SCALE),
            layer1_bias: quantize(self.layer1_bias, EXPORT_SCALE.powi(2)),
            layer2_weights: quantize(self.layer2_weights, EXPORT_SCALE),
            layer2_bias: quantize(self.layer2_bias, EXPORT_SCALE.powi(3)),
            output_weights: quantize(self.output_weights, EXPORT_SCALE),
            output_bias: round_weight(self.output_bias * EXPORT_SCALE.powi(4)),
            output_shift: 20,
            logit_scale: self.logit_scale as u32,
        }
    }

    fn mean_loss(&self, examples: &[(Vec<u32>, f64)]) -> f64 {
        if examples.is_empty() {
            return 0.0;
        }
        let total = examples
            .iter()
            .map(|(features, label)| {
                let mut input = vec![0.0; DEEP_INPUTS];
                for &feature in features {
                    if let Some(weights) = self.input_weights.get(&feature) {
                        for (value, weight) in input.iter_mut().zip(weights) {
                            *value += weight;
                        }
                    }
                }
                let (_, a1) = forward_layer(
                    &input,
                    self.layer1_weights,
                    self.layer1_bias,
                    DEEP_INPUTS,
                    DEEP_HIDDEN_1,
                );
                let (_, a2) = forward_layer(
                    &a1,
                    self.layer2_weights,
                    self.layer2_bias,
                    DEEP_HIDDEN_1,
                    DEEP_HIDDEN_2,
                );
                let output = self.output_bias
                    + a2.iter()
                        .zip(self.output_weights)
                        .map(|(value, weight)| value * weight)
                        .sum::<f64>();
                let logit = output / self.logit_scale;
                let class_weight = if *label > 0.5 {
                    POSITIVE_LABEL_WEIGHT
                } else {
                    1.0
                };
                class_weight * binary_loss(logit, *label)
            })
            .sum::<f64>();
        total / examples.len() as f64
    }
}

fn forward_layer(
    input: &[f64],
    weights: &[f64],
    bias: &[f64],
    input_width: usize,
    output_width: usize,
) -> (Vec<f64>, Vec<f64>) {
    let z = (0..output_width)
        .map(|unit| {
            bias[unit]
                + input
                    .iter()
                    .enumerate()
                    .map(|(input_unit, value)| weights[unit * input_width + input_unit] * value)
                    .sum::<f64>()
        })
        .collect::<Vec<_>>();
    let activation = z.iter().map(|&value| value.max(0.0)).collect();
    (z, activation)
}

fn binary_loss(logit: f64, label: f64) -> f64 {
    logit.max(0.0) - label * logit + (-logit.abs()).exp().ln_1p()
}

fn sigmoid(value: f64) -> f64 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exponent = value.exp();
        exponent / (1.0 + exponent)
    }
}

fn round_weight(value: f64) -> i32 {
    assert!(
        value.is_finite()
            && value.round() >= f64::from(i32::MIN)
            && value.round() <= f64::from(i32::MAX),
        "weight cannot be represented: {value}; reduce --learning-rate"
    );
    value
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

fn next_arg(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_positive(value: &str, flag: &str) -> Result<usize, String> {
    let value = value
        .parse::<usize>()
        .map_err(|error| format!("invalid {flag}: {error}"))?;
    if value == 0 {
        return Err(format!("{flag} must be positive"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mate_solver::{features::FeatureId, nnue::NnueScorer};

    // Check the ACTUAL classification SGD loop against numerical derivatives,
    // including signed embeddings and an inactive ReLU. Export rounding allows 1 unit.
    #[test]
    fn ranking_only_ignores_classification_labels() {
        let mut a = DeepModel::empty();
        let mut b = a.clone();
        let groups = vec![SiblingGroup {
            positive: vec![0],
            negative: vec![1],
        }];
        for (model, examples) in [
            (&mut a, vec![(vec![1], 1.0), (vec![2], 0.0)]),
            (&mut b, vec![(vec![1], 0.0), (vec![2], 1.0)]),
        ] {
            train_deep_model_with_ranking(
                model,
                &examples,
                None,
                20,
                1.0,
                None,
                RankingOptions {
                    groups: &groups,
                    classification: false,
                },
            )
            .unwrap();
        }
        assert_eq!(a, b);
        assert_eq!(a.output_bias, 0);
        assert_ne!(a.input_weights[&1], a.input_weights[&2]);
    }

    #[test]
    fn classification_step_matches_numerical_gradient_in_every_layer() {
        let mut inputs = BTreeMap::new();
        inputs.insert(100, vec![0.0; DEEP_INPUTS]);
        inputs.get_mut(&100).unwrap()[0] = 1.0;
        inputs.get_mut(&100).unwrap()[1] = -0.5;
        let mut w1 = vec![0.0; DEEP_INPUTS * DEEP_HIDDEN_1];
        w1[0] = 0.25;
        w1[1] = -0.125;
        w1[DEEP_INPUTS] = 0.125;
        let mut b1 = vec![-1.0; DEEP_HIDDEN_1];
        b1[0] = 0.5;
        b1[1] = 0.25;
        let mut w2 = vec![0.0; DEEP_HIDDEN_1 * DEEP_HIDDEN_2];
        w2[0] = 0.5;
        w2[1] = 0.25;
        w2[DEEP_HIDDEN_1] = 0.25;
        let mut b2 = vec![-1.0; DEEP_HIDDEN_2];
        b2[0] = 0.5;
        b2[1] = 0.25;
        let mut output = vec![0.0; DEEP_HIDDEN_2];
        output[0] = 1.0;
        output[1] = -0.5;
        let mut bias = 0.25;
        macro_rules! floating {
            () => {
                FloatingModel {
                    input_weights: &inputs,
                    layer1_weights: &w1,
                    layer1_bias: &b1,
                    layer2_weights: &w2,
                    layer2_bias: &b2,
                    output_weights: &output,
                    output_bias: bias,
                    logit_scale: 2.0,
                }
            };
        }
        for label in [0.0, 1.0] {
            let examples = [(vec![100], label)];
            let mut actual = floating!().export();
            train_deep_model(&mut actual, &examples, None, 1, 0.1, None).unwrap();
            let epsilon = 1e-5;
            macro_rules! check {
                ($parameter:expr, $actual:expr, $rate:expr, $scale:expr) => {{
                    let before = $parameter;
                    $parameter = before + epsilon;
                    let plus = floating!().mean_loss(&examples);
                    $parameter = before - epsilon;
                    let minus = floating!().mean_loss(&examples);
                    $parameter = before;
                    let gradient = (plus - minus) / (2.0 * epsilon);
                    let expected = round_weight((before - 0.1 * $rate * gradient) * $scale);
                    assert!(
                        (i64::from($actual) - i64::from(expected)).abs() <= 1,
                        "{} label={label}: actual={} expected={expected}",
                        stringify!($parameter),
                        $actual
                    );
                }};
            }
            for i in [0, 1, 2, 7] {
                check!(
                    inputs.get_mut(&100).unwrap()[i],
                    actual.input_weights[&100][i],
                    INPUT_LEARNING_RATE,
                    EXPORT_SCALE
                );
            }
            for i in [0, 1, 2, DEEP_INPUTS, 2 * DEEP_INPUTS] {
                check!(
                    w1[i],
                    actual.layer1_weights[i],
                    HIDDEN_LEARNING_RATE,
                    EXPORT_SCALE
                );
            }
            for i in [0, 1, 2] {
                check!(
                    b1[i],
                    actual.layer1_bias[i],
                    HIDDEN_LEARNING_RATE,
                    EXPORT_SCALE.powi(2)
                );
            }
            for i in [0, 1, 2, DEEP_HIDDEN_1, 2 * DEEP_HIDDEN_1] {
                check!(
                    w2[i],
                    actual.layer2_weights[i],
                    HIDDEN_LEARNING_RATE,
                    EXPORT_SCALE
                );
            }
            for i in [0, 1, 2] {
                check!(
                    b2[i],
                    actual.layer2_bias[i],
                    HIDDEN_LEARNING_RATE,
                    EXPORT_SCALE.powi(3)
                );
            }
            for i in [0, 1, 2] {
                check!(
                    output[i],
                    actual.output_weights[i],
                    OUTPUT_LEARNING_RATE,
                    EXPORT_SCALE
                );
            }
            // Deliberate bias preconditioner in the production loop: logit_scale^2.
            check!(
                bias,
                actual.output_bias,
                OUTPUT_LEARNING_RATE * 4.0,
                EXPORT_SCALE.powi(4)
            );
        }
    }

    #[test]
    #[ignore = "requires NNUE_AUDIT_MODEL and NNUE_AUDIT_EXAMPLES"]
    fn audit_real_model_against_unprojected_integer_forward() {
        let model =
            parse_deep_model(&fs::read_to_string(env::var("NNUE_AUDIT_MODEL").unwrap()).unwrap())
                .unwrap();
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        let examples = load_examples(&env::var("NNUE_AUDIT_EXAMPLES").unwrap(), Some(512)).unwrap();
        let mut previous = Vec::new();
        for (ids, _) in &examples {
            let mut input = vec![0i128; DEEP_INPUTS];
            for id in ids {
                if let Some(w) = model.input_weights.get(id) {
                    for (x, w) in input.iter_mut().zip(w) {
                        *x += i128::from(*w);
                    }
                }
            }
            let dense = |x: &[i128], w: &[i32], b: &[i32]| -> Vec<i128> {
                b.iter()
                    .enumerate()
                    .map(|(j, b)| {
                        let z = i128::from(*b)
                            + x.iter()
                                .zip(&w[j * x.len()..(j + 1) * x.len()])
                                .map(|(x, w)| x * i128::from(*w))
                                .sum::<i128>();
                        assert!(i64::try_from(z).is_ok(), "runtime intermediate overflow");
                        z.max(0)
                    })
                    .collect()
            };
            let a1 = dense(&input, &model.layer1_weights, &model.layer1_bias);
            let a2 = dense(&a1, &model.layer2_weights, &model.layer2_bias);
            let raw = i128::from(model.output_bias)
                + a2.iter()
                    .zip(&model.output_weights)
                    .map(|(a, w)| a * i128::from(*w))
                    .sum::<i128>();
            assert!(i64::try_from(raw).is_ok());
            let expected = (raw >> model.output_shift)
                .clamp(i128::from(i32::MIN), i128::from(i32::MAX))
                as i32;
            let features: Vec<_> = ids.iter().copied().map(FeatureId).collect();
            assert_eq!(scorer.score(&features), expected);
            let accumulator = scorer.accumulator(&previous);
            assert_eq!(
                scorer.score_accumulator_delta(&accumulator, &previous, &features),
                expected
            );
            previous = features;
        }
        println!(
            "audited {} real positions: direct i128, runtime full, and delta agree",
            examples.len()
        );
    }

    // Independent bounded AND/OR recursion: no DF-PN, proof numbers, or TT.
    fn reference_mate(
        position: &PositionWrapper,
        role: FeatureRole,
        depth: usize,
        budget: &mut usize,
    ) -> Option<bool> {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let moves = if role == FeatureRole::Attacker {
            position.all_checks()
        } else {
            position.all_evasions()
        };
        if moves.is_empty() {
            return Some(role == FeatureRole::Defender);
        }
        if depth == 0 {
            return None;
        }
        let decisive = role == FeatureRole::Attacker;
        let mut unknown = false;
        for mv in moves {
            let mut child = position.clone();
            child.make_move(mv);
            match reference_mate(&child, role.flip(), depth - 1, budget) {
                Some(value) if value == decisive => return Some(decisive),
                Some(_) => {}
                None => unknown = true,
            }
        }
        if unknown { None } else { Some(!decisive) }
    }

    #[test]
    #[ignore = "requires NNUE_AUDIT_EXAMPLES; checks up to 64 examples per role/label"]
    fn audit_teacher_labels_with_independent_bounded_search() {
        let text = fs::read_to_string(env::var("NNUE_AUDIT_EXAMPLES").unwrap()).unwrap();
        let mut sampled = [0; 4];
        let mut resolved = [0; 4];
        let mut mismatches = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let row: TrainingExample = serde_json::from_str(line).unwrap();
            let role = match row.role.as_str() {
                "attacker" => FeatureRole::Attacker,
                "defender" => FeatureRole::Defender,
                _ => panic!("invalid role"),
            };
            let cell = 2 * usize::from(role == FeatureRole::Defender) + usize::from(row.label);
            if sampled[cell] == 64 {
                continue;
            }
            sampled[cell] += 1;
            let position = PositionWrapper::new(
                PartialPosition::from_usi(&format!("sfen {}", row.sfen)).unwrap(),
            );
            if let Some(mate) = reference_mate(&position, role, 5, &mut 5000) {
                resolved[cell] += 1;
                if mate != (row.label == 1) {
                    mismatches.push((row.id, row.role, row.label, mate));
                }
            }
        }
        println!(
            "cells=[attacker/0,attacker/1,defender/0,defender/1] sampled={sampled:?} independently_resolved={resolved:?} mismatches={mismatches:?}"
        );
        assert!(resolved.iter().sum::<usize>() > 0);
        assert!(mismatches.is_empty());
    }

    #[test]
    fn cost_targets_follow_or_and_semantics() {
        let children = [(0, 1, 2), (1, 1, 10), (2, 0, 1), (3, 0, 8)];
        let attacker = cost_pair(&children, "defender").unwrap();
        assert_eq!((attacker.positive, attacker.negative), (vec![0], vec![1]));
        let defender = cost_pair(&children, "attacker").unwrap();
        assert_eq!((defender.positive, defender.negative), (vec![3], vec![2]));
        assert!(cost_pair(&[(0, 1, 3), (1, 1, 5)], "defender").is_none());
        assert!(cost_pair(&[(0, 0, 1), (1, 0, 10)], "defender").is_none());
        assert!(cost_pair(&[(0, 1, 1), (1, 1, 10)], "attacker").is_none());
        assert!(cost_pair(&[(0, 1, 0), (1, 1, 10)], "defender").is_none());
    }

    #[test]
    fn pair_gradients_match_finite_differences_and_cancel_bias() {
        let mut inputs = BTreeMap::new();
        inputs.insert(1, vec![0.02; DEEP_INPUTS]);
        inputs.insert(2, vec![0.01; DEEP_INPUTS]);
        inputs.insert(3, vec![0.03; DEEP_INPUTS]);
        let mut w1 = vec![0.01; DEEP_INPUTS * DEEP_HIDDEN_1];
        let b1 = vec![0.02; DEEP_HIDDEN_1];
        let w2 = vec![0.03; DEEP_HIDDEN_1 * DEEP_HIDDEN_2];
        let b2 = vec![0.04; DEEP_HIDDEN_2];
        let output = vec![0.05; DEEP_HIDDEN_2];
        let make = |w1: &[f64], bias, positive: &[u32], negative: &[u32]| {
            FloatingModel {
                input_weights: &inputs,
                layer1_weights: w1,
                layer1_bias: &b1,
                layer2_weights: &w2,
                layer2_bias: &b2,
                output_weights: &output,
                output_bias: bias,
                logit_scale: 2.0,
            }
            .pair_gradients(positive, negative)
        };
        let (p, n, loss) = make(&w1, 0.0, &[1, 3], &[2, 3]);
        let epsilon = 1e-6;
        w1[0] += epsilon;
        let plus = make(&w1, 0.0, &[1, 3], &[2, 3]).2;
        w1[0] -= 2.0 * epsilon;
        let minus = make(&w1, 0.0, &[1, 3], &[2, 3]).2;
        w1[0] += epsilon;
        assert!(((plus - minus) / (2.0 * epsilon) - (p.w1[0] + n.w1[0])).abs() < 1e-8);
        assert!((make(&w1, 1000.0, &[1, 3], &[2, 3]).2 - loss).abs() < 1e-12);
        subtract_gradient(&mut w1, &p.w1, 0.01);
        subtract_gradient(&mut w1, &n.w1, 0.01);
        assert!(make(&w1, 0.0, &[1, 3], &[2, 3]).2 < loss);
        let (p, n, _) = make(&w1, 0.0, &[1, 3], &[1, 3]);
        assert!(
            p.input
                .iter()
                .zip(n.input)
                .all(|(p, n)| (p + n).abs() < 1e-12)
        );
        assert!(p.w1.iter().zip(n.w1).all(|(p, n)| (p + n).abs() < 1e-12));
    }

    #[test]
    fn learns_opposite_labels_for_translated_positions() {
        let examples: Vec<_> = [
            ("8k/7G1/7K1/9/9/9/9/9/9 w - 1", 1.0),
            ("9/8k/7G1/7K1/9/9/9/9/9 w - 1", 0.0),
        ]
        .into_iter()
        .map(|(sfen, label)| {
            let position = PartialPosition::from_usi(&format!("sfen {sfen}")).unwrap();
            (
                position_features(&PositionWrapper::new(position), FeatureRole::Defender)
                    .into_iter()
                    .map(|f| f.0)
                    .collect(),
                label,
            )
        })
        .collect();
        let mut model = DeepModel::empty();
        train_deep_model(&mut model, &examples, None, 1500, 0.1, None).unwrap();
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        for (features, label) in examples {
            let features: Vec<_> = features.into_iter().map(FeatureId).collect();
            assert_eq!(scorer.score(&features) > 0, label == 1.0);
        }
    }

    #[test]
    fn saturated_wrong_model_can_recover() {
        let mut model = DeepModel::empty();
        model.output_bias = -2000;
        train_deep_model(&mut model, &[(vec![100], 1.0)], None, 1000, 0.01, None).unwrap();
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        assert!(scorer.score(&[FeatureId(100)]) > 0);
    }

    #[test]
    fn confidently_wrong_prediction_keeps_a_corrective_gradient() {
        for logit in [-100.0, 100.0] {
            let label = if logit < 0.0 { 1.0 } else { 0.0 };
            let gradient = sigmoid(logit) - label;
            assert!(gradient.abs() > 0.99);
            assert!(binary_loss(logit - gradient, label) < binary_loss(logit, label));
        }
    }

    #[test]
    fn fixed_point_export_preserves_fractional_weights() {
        let mut inputs = BTreeMap::new();
        inputs.insert(100, vec![0.25; DEEP_INPUTS]);
        let l1 = vec![0.125; DEEP_INPUTS * DEEP_HIDDEN_1];
        let b1 = vec![0.25; DEEP_HIDDEN_1];
        let l2 = vec![0.125; DEEP_HIDDEN_1 * DEEP_HIDDEN_2];
        let b2 = vec![0.25; DEEP_HIDDEN_2];
        let output = vec![0.125; DEEP_HIDDEN_2];
        let floating = FloatingModel {
            input_weights: &inputs,
            layer1_weights: &l1,
            layer1_bias: &b1,
            layer2_weights: &l2,
            layer2_bias: &b2,
            output_weights: &output,
            output_bias: 0.25,
            logit_scale: 127.0,
        };
        let mut model = floating.export();
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        assert_eq!(scorer.score(&[FeatureId(100)]), 261);
        assert!(scorer.score(&[FeatureId(100)]) > scorer.score(&[]));
        let before = model.to_text();
        train_deep_model(&mut model, &[(vec![100], 1.0)], None, 1, 1e-30, None).unwrap();
        assert_eq!(model.to_text(), before, "reloading must honor output_shift");
    }

    #[test]
    fn backpropagation_learns_a_separable_fixture() {
        let mut model = DeepModel::empty();
        train_deep_model(
            &mut model,
            &[([100].to_vec(), 1.0), ([200].to_vec(), 0.0)],
            None,
            // The model is exported with integer weights, so use enough steps
            // for the separable fixture to produce a visible score gap.
            1_000,
            1.0,
            None,
        )
        .unwrap();
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        assert_ne!(
            scorer.score(&[FeatureId(100)]),
            scorer.score(&[FeatureId(200)])
        );
    }
}
