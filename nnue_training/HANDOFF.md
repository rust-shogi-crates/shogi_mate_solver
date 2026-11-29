# NNUE作業の引き継ぎ（2026-11-29）

## 現在地

作業先は `shogi_mate_solver-worktrees/issue-16-pr7-trained-model-rollout`。以下はこのworktreeのルートで実行する。

- 学習・最終比較は完了。コードの保存状況は `git log -1 --oneline` と `git status --short` で確認する。pushは未実施。
- 教師生成の元局面を誤って玉方と扱っていた。攻め方へ修正し、非王手の分岐を玉方の教師にする処理も修正した。旧 `--root-role defender` のYaneuraOu教師は再生成が必要。
- 修正後の教師8456件、分類／順位学習各10 epochs。検証で選んだ順位学習epoch 9を固定して評価した。
- 最終方式は **epoch 9＋応手数優先**。通常のデフォルトは変更していない。`--nnue-reply-count-prior` が必要。
- 未使用256局面（詰み128・不詰み128、過去の512局面とも元局面が重複しない）で交互に5回評価済み。

| 項目 | 初期モデル・通常順 | epoch 9＋応手数優先 |
|---|---:|---:|
| DF-PN探索局面数 | 12940 | 10566 |
| eval探索局面数 | 158086 | 65961 |
| DF-PN正答数／上限到達 | 256／0 | 256／0 |
| eval正答数／上限到達 | 253／3 | 255／1 |
| DF-PN時間中央値（ms） | 635.000 | 1723.388 |
| eval時間中央値（ms） | 4029.576 | 5234.190 |

**探索局面数は減ったが、追加の合法手生成により時間は増えた。高速化できたとは言えない。** コミットするなら教師修正と検証済みの実験オプションとして扱い、応手数優先を無条件にデフォルト化しない。

## 最初に結果を見る（再学習不要）

```sh
cat nnue_training/work/reply-confirm-20261129/reply-final-metrics.json
cat nnue_training/work/correct-root-20261129/comparison/metrics.json
cat nnue_training/work/correct-root-20261129/run.log
```

- 選択モデル：`nnue_training/work/correct-root-20261129/comparison/ranking/checkpoints/epoch009.nnue`
- 初期モデル：`nnue_training/work/correct-root-20261129/comparison/initial.nnue`
- 最終評価データ：`nnue_training/work/reply-confirm-20261129/reply-final.jsonl`
- 最終評価の全コマンド：`nnue_training/work/reply-confirm-20261129/reply-final-commands.sh`
- 固定条件・データSHA-384：`nnue_training/work/reply-confirm-20261129/reply-final-manifest.json`
- 学習条件・分割・全epoch：`nnue_training/work/correct-root-20261129/comparison/` の `manifest.json`、`split-audit.json`、`metrics.json`、`commands.sh`

## 最終比較を手元で再実行する

既存の結果を上書きしない。`OUT` が新しい結果の保存先になる。

```sh
cargo build --release --locked -p benchmark_harness
RUN=nnue_training/work/correct-root-20261129/comparison
DATA=nnue_training/work/reply-confirm-20261129/reply-final.jsonl
OUT=$(mktemp -d nnue_training/work/manual-eval-XXXXXX)
echo "$OUT"

./target/release/benchmark_harness run --strict \
  --move-ordering=nnue-model \
  --nnue-model="$RUN/initial.nnue" \
  --max-positions=20000 \
  "$DATA" > "$OUT/nnue-initial.jsonl" 2> "$OUT/nnue-initial.log"

./target/release/benchmark_harness run --strict \
  --move-ordering=nnue-model \
  --nnue-model="$RUN/ranking/checkpoints/epoch009.nnue" \
  --nnue-reply-count-prior \
  --max-positions=20000 \
  "$DATA" > "$OUT/nnue-epoch009.jsonl" 2> "$OUT/nnue-epoch009.log"

ruby ops/yaneuraou-learn/table.rb "$OUT" | tee "$OUT/table.md"
```

これは既知の最終テストの再現確認。ここでモデルや設定を選び直した場合、そのデータを未使用テストとは呼べない。新しい改善案の最終評価には別のsource_idを確保する。

## 学習だけを同じ条件でやり直す

教師の再生成は不要。約1万件の抽出・分割・10 epochs・各epochの探索評価を既存スクリプトが実行する。元データから再生成する手順は `nnue_training/yaneuraou-learning.md` を参照する。

```sh
cargo build --release --locked -p nnue_training --bins -p benchmark_harness
NEXT=$(mktemp -d nnue_training/work/manual-train-XXXXXX)
echo "$NEXT"
ruby nnue_training/compare_sibling_ranking.rb \
  nnue_training/work/correct-root-20261129/groups-full.jsonl \
  "$NEXT/comparison" > "$NEXT/run.log" 2>&1
```

確認先は `$NEXT/run.log`、`$NEXT/comparison/metrics.json`、各方式の `train.log`。既存の出力フォルダを指定すると停止する。途中の整数モデルからの再開は浮動小数点重みが失われるため、ここでは新しいフォルダで10 epochsを最初から実行する。

## 残作業とコミット範囲

- 必要なら応手数優先の追加計算コストを削減する。現状で実行時間の改善を主張しない。
- 作業ツリーには以前からの順位学習・コスト学習・補間実験も含まれる。差分を確認してコミット範囲を確定する。
- `base.jsonl`、`current.jsonl`、`nnue-trained.nnue` とその圧縮ファイルはユーザーの未追跡成果物。ステージしない。`nnue_training/work/` のモデル・実験結果も含めない。
- リリースのworkspaceテストは69件成功、監査テスト2件は別実行で成功。教師監査は238件で一致、18件は判定できず未確定。pre-commitはコード変更まで成功。追加したこの引き継ぎ文書は別途チェックする。
- 未確定のDF-PN結果を詰み扱いする評価バグも修正済み。新しい結果は `unknown` を正答に数えない。
