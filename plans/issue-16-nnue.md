# Issue 16 NNUE Move Ordering Plan

## Plan status

Canonical issue-level checklist. Its wording does not activate a workflow mode.

This file is the issue-level control plan for the remaining NNUE move-ordering work. It is intended to be merged into `main` and used to spawn smaller PRs. Do not implement multiple remaining PRs from this file in one PR.

Each implementation PR should:

- Start from current `origin/HEAD` after `git fetch --prune`.
- Use its own `codex/issue-16-...` branch and dedicated worktree.
- Treat this file under `plans/` as the canonical implementation plan and update
  its checklist in the implementation PR.
- Mark implementation, functional-test, and self-review items `[x]` once they
  are completed and validated in the PR; do not wait for merge.
- Keep default solver behavior unchanged unless the PR explicitly introduces an opt-in mode.
- Preserve exact mate/no-mate correctness; learned scoring may only change candidate move order.
- Do not create a duplicate PR-local plan or research note when the canonical
  plan is sufficient. Durable guidance belongs under `plans/`.

If the suggested branch or worktree already exists, create a fresh uniquely
named branch and dedicated worktree unless the user explicitly asks to
continue the existing one. Treat sibling worktrees and their untracked files
as unrelated user work; do not inspect, rely on, modify, or delete them unless
explicitly requested.

## Current State

- Done: move-ordering abstraction, merged as PR #18.
- Done: root search stats exposure, merged as PR #19.
- Done: ordering quality benchmark metrics, merged as PR #20.
- Done: deterministic static feature extraction, merged as PR #21.
- Done: NNUE-style inference runtime, merged as PR #23.

The remaining work starts from the merged NNUE runtime. PR 6 is the current implementation PR and adds the first training-example and learning path without committing generated datasets or trained weights.

## Remaining PRs

### [x] PR 4: Baseline Learned-Score Interface

- Suggested branch: `codex/issue-16-learned-score-interface`.
- Purpose: introduce the model-neutral runtime seam between extracted features and move ordering.
- Implementation:
  - [x] Define a small integer scorer interface over candidate features or child positions.
  - [x] Add a trivial fixture scorer for tests, such as all-zero scores or a hand-written deterministic table.
  - [x] Integrate score-based tie-breaking behind an explicit opt-in mode.
  - [x] Keep current default ordering unchanged.
- Functional test:
  - Run `mate_solver` in default mode and fixture-score mode on SFENs where candidate ordering can differ.
  - Inspect verbose output or benchmark metrics to confirm fixture scoring affects only explicitly enabled runs.
- Self review:
  - [x] Add automated tests proving default ordering remains unchanged.
  - [x] Add tests proving fixture scores change order only under the opt-in mode.
  - Confirm the interface does not commit the project to a specific NNUE architecture or file format.

### [x] PR 5: NNUE-Style Inference Runtime

- Suggested branch: `codex/issue-16-pr5-nnue-inference`.
- Purpose: add deterministic runtime inference suitable for move ordering.
- Implementation:
  - [x] Decide whether fixture weights are embedded Rust constants or loaded from a file.
  - [x] Get approval before adding runtime dependencies for serialization, numeric arrays, or model loading.
  - [x] Add minimal fixed-point or integer NNUE-style inference.
  - [x] Add a tiny non-quality fixture model for correctness tests.
- Functional test:
  - Run `mate_solver` with the fixture NNUE mode on selected SFENs.
  - Inspect selected move/order diagnostics.
  - Rerun the same command and confirm identical output.
  - If file loading exists, try invalid and missing model inputs.
- Self review:
  - [x] Add inference arithmetic tests and deterministic ordering tests.
  - Run a release-mode benchmark smoke test.
  - Measure release binary size before and after if a model or dependency is embedded.
  - Confirm model/mode selection is explicit and default behavior remains unchanged.

### [x] PR 6: Training and Learning Pipeline

- Suggested branch: `codex/issue-16-pr6-nnue-training`.
- Purpose: create the tooling path from solved/search data to runtime weights.
- Implementation:
  - [x] Add tooling to generate training examples.
  - [x] Add deterministic mirror/replay augmentation with source, transform, and ply metadata.
  - [x] Define one mate/nomate label per generated position under the selected evaluator; do not include a candidate move in the training example.
  - [x] Add a configurable generation timeout that writes partial output instead of running indefinitely.
  - [x] Add learning tooling for the versioned runtime weight format.
  - [x] Require `learn` to take an initial model and add `init` for creating a placeholder model.
  - [x] Keep NNUE and training artifacts in the worktree under an ignored directory.
  - [x] Share versioned model parsing between runtime inference and `nnue_training`.
  - [x] Move search limits into `SearchConfig`, support deterministic position limits, and make native deadlines safe on WASM.
  - [x] Keep generated large datasets and trained weights out of the repository unless explicitly approved.
- Functional test:
  - Run the training command on a tiny local fixture.
  - Inspect generated examples and learned weights.
  - Load the learned fixture through the runtime path and confirm it produces usable output.
- Self review:
  - [x] Add smoke or round-trip tests.
  - Confirm training dependencies are separate from solver runtime dependencies.
  - Confirm generated artifacts are either intentionally committed small fixtures or ignored/external.

### [ ] PR 7: Trained Model Rollout

- Suggested branch: `codex/issue-16-trained-model-rollout`.
- Purpose: connect a real trained model to the solver in an evidence-driven way.
- Implementation:
  - [ ] Add or reference a real trained model using the multi-layer format.
  - [x] Extend runtime inference from the two-unit fixture to `512 -> 32 -> 32 -> 1`.
  - [x] Extend model parsing and learning/export for the multi-layer format.
  - [x] Expose the model's raw logit and a fixed-point sigmoid probability separately.
  - [x] Emit the probability with per-example scores and document its calibration limits.
  - [x] Define and apply an explicit logit scale so small raw scores do not saturate probability output.
  - [x] Evaluate post-move child positions with NNUE position features only.
  - [x] Add a `--max-positions` limit to normal solving and benchmark runs.
  - [x] Add incremental NNUE delta evaluation after child-position evaluation is correct.
  - [x] Expose it through an explicit option first.
  - [x] Expose model text/bytes loading APIs for library and WASM consumers.
  - [x] Add deterministic YaneuraOu SFEN sampling and solver-labeled derived-position generation.
  - [ ] Consider default enablement only after benchmark evidence supports it.
- Functional test:
  - [x] Run the solver manually with and without the trained-model option on representative SFENs.
  - [x] Inspect answers, runtime summaries, and search summaries.
  - [x] Confirm failures are clear when the model artifact is unavailable or incompatible.
- Self review:
  - [x] Run full automated correctness tests.
  - [x] Compare release benchmarks against the previous default.
  - Measure release binary size if the model is embedded.
  - Keep default enablement evidence-driven; do not enable by default if search work or runtime does not improve.

## Follow-up TODOs from training and inference review

### [x] 1. Represent the defending king's absolute position

- Problem: board features contain only offsets from the defending king. Translating every piece produces identical features even when board edges change the mate result.
- Reproduction (White defender to move): `8k/7G1/7K1/9/9/9/9/9/9 w - 1` is mate, while `9/8k/7G1/7K1/9/9/9/9/9 w - 1` is non-mate. Both received score 117 with the tested trained model.
- [x] Implementation: add defending-king square features (IDs 100–180), shared by training and full/incremental inference; require `feature_version 2` and reject legacy models. Existing SFEN datasets remain reusable.
- [x] Functional test: initialize, train, export, and score the two positions above through the release CLI; confirm opposite score signs and rejection of legacy models.
- [x] Self review: regression tests cover full/incremental feature and score equivalence after king moves of both colors, captures, drops, and promotions, plus missing/unsupported/duplicate feature versions. All workspace release tests pass.

### [x] 3. Evaluate NNUE ordering across existing move categories

- Problem: DF-PN sorts by the existing normal-move/drop-piece category before the NNUE score. A highly rated drop cannot precede a normal move. This is the current tie-breaking design, not a reversed-score bug.
- [x] Implementation: use `nnue-model` for DF-PN score ordering across categories in both CLIs and the library API. Remove the separate global-mode name; defaults, fixture modes, and eval table priority remain unchanged.
- [x] Functional test: compare two fixed models without retraining on 32 training-derived, 32 validation, and 5 external positions, with five alternating runs per mode. All answers correct, no position limits reached.
- [x] Self review: all 60 tests pass; regressions cover cross-category ranking for both colors and roles, deterministic ties, and category precedence in the current mode. Keep the new behavior opt-in. The user model reduced external DF-PN nodes 2309→1550 and mean time 50.679→38.571 ms; eval time 94.012→80.361 ms. Results are local under `nnue_training/work/global-order-20261103-run2/`.

### [ ] 4. Give distinct generated positions distinct example IDs

- Problem: `prepare_yaneuraou` builds IDs from source, transform, and ply only. Different branches at the same ply can receive the same ID. The reviewed 10,000 training and 1,000 test examples contained 23 repeated-ID occurrences with different SFENs.
- [ ] Implementation: include deterministic branch or position identity in example IDs while preserving `source_id` for dataset splitting.
- [ ] Functional test: generate multiple branches at the same ply and confirm distinct positions have distinct IDs and repeated runs produce stable IDs.
- [ ] Self review: check sampling and evaluation-result matching with the new IDs; regenerate affected datasets before comparing new results.

## King-neighbor feature experiment (2026-11-02)

- Tested eight neighboring squares with four states each: off-board, empty, defender piece, attacker piece. Full and incremental evaluation passed regression tests.
- Compared against feature version 2 using the same audited 10,000 training / 1,000 test examples, initial weights, and 10 epochs. Evaluated each exported model on 32 fixed search positions.
- Final integer-model train/test loss: baseline 0.052268 / 1.334930; neighbors 0.060804 / 1.340870. All 32 search positions remained correct.
- On five unrelated positions, final-model DF-PN nodes increased from 2286 to 2380. Comparing each variant's minimum-test-loss checkpoint reduced nodes (2394 to 2237), but neither comparison improved elapsed time. This small experiment does not establish a speed benefit.
- Adoption deferred; normal code remains feature version 2. Reproduction commands, metrics, models, and the experimental patch are retained locally under `nnue_training/work/king-neighbors-20261102/` (ignored artifacts).

## Defender HalfKP experiment (2026-11-02)

- Replaced relative board features with defending-king square × non-king piece information; paired existing hand-count buckets with the king square. This single-perspective variant does not reproduce YaneuraOu's full encoding or architecture.
- Used the same audited 10,000 training / 1,000 test examples, initialization procedure, and 10 epochs as the king-neighbor experiment. All 58 tests passed, including incremental updates of hand features when the king moves.
- Final integer-model train/test loss: baseline 0.052268 / 1.334930; HalfKP 0.138833 / 2.185923. All epochs solved the fixed 32 search positions correctly.
- On five unrelated positions, final-model DF-PN nodes changed from 2286 to 2253, but eval nodes increased from 8030 to 16884. HalfKP's best-test-loss checkpoint was epoch 1 (50% classification accuracy); its DF-PN/eval nodes were 1769/7762 versus the initial model's 1755/8019. No consistent benefit established.
- Learned feature count increased from 6401 to 61238, and model text size from 7583684 to 65951437 bytes. Adoption deferred; normal code remains version 2. Patch, commands, models, and metrics are retained locally under `nnue_training/work/halfkp-20261102/` (ignored artifacts).

## Color and mirror normalization experiment (2026-11-02)

- [x] Implementation: feature version 5 rotates/swaps colors to a White defender and reflects the board to king files 1–5. Center-file or missing-king cases use board order to resolve mirror ties. Normalize hand colors and side-to-move, retain attacker/defender role, and sort active features.
- [x] Functional test: same 10,000 training / 1,000 test examples and 10 epochs; verified zero symmetry-equivalent positions across splits. Final integer-model test loss improved 1.334930→0.967210 and classification accuracy 74.9%→79.1%; model text shrank 7583684→5296212 bytes.
- [x] Self review: 59 workspace release tests passed, including rotation/color-swap and mirror invariance, missing kings, center-file tie switches, and full/incremental equivalence. Older feature versions are rejected.
- Both variants reached minimum test loss at epoch 4 (0.776197→0.625767). On five unrelated positions, epoch-4 eval nodes fell 11335→9197 and mean time 195.646→149.350 ms across five alternating runs. Final-epoch eval was slower, so no uniform speed improvement is claimed.
- Retain the implementation in the working tree. Existing models require reinitialization and retraining; existing SFEN teachers remain usable after checking symmetry-aware split overlap. Detailed commands, models, logs, metrics, and patch are local under `nnue_training/work/symmetry-20261102/` (ignored artifacts).

## Cross-Cutting Rules

- Use deterministic integer or fixed-point scores in sort keys unless there is a strong reason to use floats.
- Include deterministic tie-breakers for equal scores.
- Keep attacker OR-node and defender AND-node scoring objectives distinct.
- Keep runtime inference independent from training dependencies.
- Version any model format and reject incompatible weights clearly.
- Prefer release-mode benchmarks for performance comparisons.
- Do not commit large datasets or generated trained models without explicit approval.

## Sibling ranking experiment (2026-11-03)

- [x] Implementation: optional `learn --sibling-ranking` adds one resolved positive/negative sibling pair per mixed parent per epoch. The pair uses the same pre-update weights for both gradients; output bias cancels. Classification-only remains the default. `prepare_siblings` records parent/child correspondence, independently resolves children, and retains unknown labels as null for exclusion.
- [x] Functional test: the first 6000-parent pilot produced 10000 training / 3323 validation / 1559 test examples. Its child-position benchmark was too easy (128 test positions required only 404 DF-PN nodes), and validation selected epoch 0 for both arms. Do not interpret that as evidence of equivalent learned ordering.
- A second experiment used 20000 fresh attacker parents, with zero source or canonical-feature overlap against the pilot. Source/canonical-position connected components were split 60/20/20 with a fixed seed. Train: 10000 examples (5094 positive), including 182 mixed parents; validation: 5758 examples / 63 mixed parents; final test: 5941 examples / 58 mixed parents. All split-pair source and canonical-feature overlaps were zero.
- Each arm trained for 10 epochs from the same initial model at learning rate 0.01. Every exported epoch was measured on 32 training and 32 validation parents having both known winning and losing moves. Validation selected epoch 8 for classification-only and epoch 5 for ranking using DF-PN errors, limits, nodes, integer-model validation BCE, then epoch. Final test was untouched until both selections were fixed.
- On 32 held-out mixed attacker parents, both arms solved every position without hitting limits. Classification-only vs ranking: DF-PN nodes 358 vs 378 (+5.6%); eval nodes 1507 vs 1706 (+13.2%). Median total times over three alternating runs: DF-PN 22.399 vs 23.703 ms; eval 43.341 vs 50.727 ms. Integer-model weighted test BCE: 1.451887 vs 1.123375. Mean per-parent pair accuracy (ties count as half): 65.589% vs 65.374%. Lower classification loss did not translate into better ordering.
- No benefit established; keep ranking experimental and disabled by default. This small parent benchmark contains only mate roots, and teacher search thresholds favor easily resolved children. It does not establish performance on general non-mate or difficult unknown positions. No post-test tuning or model reselection was performed.
- [x] Self review: 62 workspace release tests passed, including finite-difference ranking gradients, shared-feature cancellation, and unresolved/role label handling. Ruby syntax, formatting, pre-commit, and clippy for the changed binaries passed. Workspace-wide clippy additionally finds two existing warnings in `prepare_yaneuraou.rs` (manual_is_multiple_of and needless_borrow), outside this patch.
- Artifacts: `nnue_training/work/sibling-ranking-20261103/`; main comparison: `parent-comparison/metrics.json`, `commands.sh`, `split-audit.json`, `manifest.json`, and `protocol.rb`. The pilot remains in `comparison/`. Release `learn` size: 710368 → 733248 bytes (+22880); inference code is unchanged.

## Decisive sibling cost experiment (2026-11-03)

- [x] Implementation: `prepare_siblings` now records independently searched child `search_positions`. Optional `learn --cost-ranking` adds one cheapest/most-expensive same-label decisive pair per parent, requiring a cost ratio of at least 2. Attacker parents prefer cheaper mate proofs (higher score); defender parents prefer cheaper escape proofs (lower score). Non-decisive outcomes and unresolved children do not supply cost pairs. Classification remains the default; inference is unchanged.
- [x] Functional test: extracted 30000 attacker-parent candidates, one per source, excluding sources in both previous ranking pilots. 14263 parents had multiple legal checking moves; 302 had qualifying cost pairs. Confirmed zero canonical-feature and source overlap with previous pilots. Split whole source/canonical-position components 60/20/20 using `cost-ranking-parents-v1`; all cross-split overlaps were zero.
- Same initial model and learning rate 0.01; each arm trained 10 epochs on 10000 examples (5208 positive), including 167 cost pairs. Validation: 9273 examples / 73 cost pairs. Final test: 9388 examples / 62 cost pairs. Every exported epoch was evaluated on 32 training and 32 validation parents with multiple known mating moves of different proof cost.
- Validation DF-PN nodes: initial model 151; best learned classification checkpoint 383 (epoch 7); best learned cost-ranking checkpoint 296 (epoch 9). Cost ranking reduced nodes against the best learned classification checkpoint by 22.7%, but remained 96.0% above initialization. The cost-ranking validation pair accuracy at epoch 9 was 62.329%; this did not yield better overall search than the initial move order.
- The predeclared selection rule includes epoch 0 and selected it for BOTH arms. On 32 untouched test parents, both therefore used the identical initial model: 32/32 correct, no limits, 255 DF-PN nodes and 1035 eval nodes. Do not present this equal final result as evidence that the learned models are equivalent, or select learned checkpoints again using this test. Integer-model test BCE was 0.960483 for the selected initial model.
- No improvement over initialization established; keep cost ranking experimental and disabled by default. Teacher cost is isolated child-search cost under the existing move order, not total cost after NNUE reorders descendants. Sampling/low proof thresholds favor easy children; all benchmark roots are mate, and only attacker-parent costs were evaluated (defender direction is unit-tested).
- [x] Self review: cost-pair OR/AND direction, ratio threshold, non-decisive exclusions, and zero-cost rejection tested; unchanged ranking gradients retain finite-difference coverage. Artifacts under `nnue_training/work/cost-ranking-20261103/`: `run.log`, `freshness-audit.json`, and `comparison/{metrics.json,commands.sh,split-audit.json,manifest.json,protocol.rb}`. Release `learn`: 733248 → 756512 bytes (+23264); `prepare_siblings`: 740032 → 740032 bytes.

## Rank-prior interpolation experiment (2026-11-04)

- [x] Implementation: optional `--nnue-ordering-strength=0..100` on both CLIs interpolates original candidate-generation rank and role-adjusted NNUE rank. Default 100 preserves global NNUE ordering. Zero skips NNUE candidate scoring and preserves generation order, not `current` mode's move-category preference. Eval's TT primary ordering stays ahead of interpolation. Integer rank keys and input-index ties are deterministic.
- [x] Functional test: fixed the model before measuring (`cost-ranking-20261103/comparison/classification/checkpoints/epoch007.nnue`), with no retraining. Generated 14151 new attacker parents from 30000 source-distinct candidates, excluding sources used by previous pilots. Confirmed no canonical-feature/source overlap with earlier teacher groups (including this model's training groups). Connected components give disjoint validation/test families. Validation: 128 parents (64 mate/64 nomate); final test: 256 (128/128). Unknown parents were excluded; non-mate requires every legal candidate to be resolved non-mate.
- Predeclared strengths 0/25/50/75/100 were measured three times on validation. DF-PN nodes were 1481/1478/1486/1611/1682; node-first selection chose 25. Only then measured 0, 25, and 100 five times on final test with alternating order. All runs solved all positions correctly without limits.
- Final test, strength 0 / 25 / 100: DF-PN nodes 3112 / 3138 / 3260; eval nodes 4517 / 4586 / 5543. Median total DF-PN time 121.212 / 155.381 / 167.065 ms; eval 35.737 / 43.417 / 68.282 ms. Strength 25 improved time versus 100 (DF-PN 7.0%, eval 36.4%), but strength 0 was still faster and visited fewer nodes. Do not claim a benefit from NNUE over generation order on this model/data, or change the default based on this result. This is the earlier small classification model, not the user's large trained model.
- [x] Self review: rank interpolation endpoints, intermediate ties and TT priority tested. Compatibility checks on 128 validation positions compare every result field except elapsed time: old binary == new default == explicit 100; old initial-model order == strength 0. Invalid range/mode combinations are rejected by both CLIs. Full workspace release tests, changed-target clippy and pre-commit checked.
- Artifacts remain in the directory named at the experiment's start: `nnue_training/work/rank-prior-20261103/`. Main results: `comparison/metrics.json`, `commands.sh`, `split-audit.json`, `manifest.json`, `compatibility-check.json`; progress in `run.log`. Release sizes: `mate_solver` 746528 → 766928 bytes (+20400), `benchmark_harness` 913856 → 918112 bytes (+4256).

## Learning audit and correction to experimental interpretation (2026-11-04)

- Found an experimental-data defect: both `sibling-ranking-20261103/parent-comparison` and `cost-ranking-20261103/comparison` trained on 10000 defender-to-move children and ZERO attacker-to-move examples. Parent input selection had retained only attacker parents. Validation also contained only defenders. The later rank-prior experiment reused the cost experiment's classification epoch-7 model and inherits this limitation.
- The cost experiment's model lacks input embeddings 0 and 10 (attacker role / normalized attacker turn); 1 and 11 are present. This is stronger evidence than aggregate loss alone. The user's root `nnue-trained.nnue` has all four embeddings: do not attribute its original performance problem to this experimental defect without auditing its own training distribution.
- Earlier timing/node measurements remain observations of those restricted models, but the negative outcomes do NOT establish that ranking, cost supervision, or NNUE in general cannot help. The prior experimental interpretation was too broad. Correct the role coverage before drawing conclusions from another full-search comparison.
- Also observed overfitting in cost classification: exported-model training BCE 0.5357→0.0371 while validation BCE 0.7748→1.3550 (epochs 1→10). The experiment did not demonstrate generalization; aggregate training loss falling was insufficient evidence.
- Added a pre-training coverage check to `compare_sibling_ranking.rb`: every split must include both labels for both roles. It rejects the old one-role groups before copying binaries or training. Record role/label counts in the split audit and per-role loss/accuracy in metrics. Do not silently reinterpret or overwrite prior artifacts.
- Independently checked the actual classification SGD step against numerical derivatives for selected input, dense-weight, bias and output coordinates, with positive/negative labels, signed embeddings and inactive ReLUs. Updates agree within one integer export rounding unit; the output-bias logit-scale-squared preconditioner is explicitly accounted for. This is not exhaustive verification of every parameter/state.
- For the experimental epoch-7 model and the user's `nnue-trained.nnue`, separately checked 512 real positions each: unprojected i128 forward calculation, runtime full evaluation and accumulator-delta evaluation agree. No detected i64 overflow on these cases. This verifies the exported models' forward computation, not that float-to-integer quantization preserves every ranking.
- Independent bounded AND/OR teacher audit (no DF-PN or TT): sampled 64 cases per role/label, resolved 61/64 attacker-negative, 64/64 attacker-positive, 64/64 defender-negative, 62/64 defender-positive. Zero contradictions among 251 resolved; five remain unknown. Sample from the mixed-role first sibling pilot, not an exhaustive audit of the large regenerated corpus.
- Audit artifacts: `nnue_training/work/learning-audit-20261104/`. Added regression/audit tests; training-update formulas and inference behavior were not changed. Next meaningful comparison must restore both roles and report held-out role-specific metrics before interpreting search performance.

## Corrected both-role classification experiment (2026-11-04)

- [x] Implementation: added `classification` mode to the existing comparison runner. It deduplicates canonical positions, rejects contradictory labels, and requires 2500 training examples per role/label cell (10000 total), plus 1000 per cell in validation and final test (4000 each). Whole source/canonical-feature components are split before balancing. All cross-split overlaps are zero. Classification alone runs ten uninterrupted epochs at learning rate 0.01. Exported role-mean validation BCE selects the checkpoint, including epoch 0; final test never selects it.
- [x] Functional test: excluded 85295 previously used source IDs, selected 40000 parent candidates of each role, and regenerated 58844 multi-move parents (39999 defender, 18845 attacker). Unknown children were excluded, not labeled negative. Independently checked 64 examples per role/label cell: 250 resolved consistently, six unknown, zero contradictions. The old defender-only dataset is rejected before training.
- Every exported epoch was scored on train/validation examples and 32 search parents per split. Epoch 2 was selected: exported train BCE 0.478925, validation BCE 0.645944. Epoch 10 has lower train BCE 0.085541 but worse validation BCE 0.994216: overfitting remains.
- Final classification test: initial BCE 0.960857 / accuracy 50.00%; selected model BCE 0.607807 / accuracy 79.90%. Attacker: BCE 0.608580, accuracy 80.75%; defender: BCE 0.607033, accuracy 79.05%. Both roles show held-out improvement on the balanced dataset.
- Final search test (32 mixed-label attacker parents, all mate), initial vs selected: DF-PN nodes 230 vs 464; eval nodes 991 vs 2513. All runs solved 32/32 without limits. Three alternating repetitions give median DF-PN 12.675 vs 22.605 ms, eval 42.772 vs 69.444 ms. Correcting role coverage establishes classification generalization here, but does NOT improve search ordering. Do not broaden this all-mate sample to general search performance or reuse its test for tuning.
- Artifacts: `nnue_training/work/both-roles-20261104/comparison-complete/{results.md,metrics.json,commands.sh,manifest.json,split-audit.json,checkpoint-sha384.json}`; execution log `rerun.log` in the parent folder. The first run stopped at the initial-baseline test because its output directory was missing. The runner now creates it; rerun conditions/selection were unchanged and all ten checkpoints are byte-identical to the first run. Ten-epoch training took 8.222 s. No training-gradient or inference formulas changed in this correction.
