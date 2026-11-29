# nnue_training

`nnue_training`には、初期モデルを作る`init`、benchmarkの検索結果からmove-ordering用の学習例を生成する`generate`、学習例からモデルを学習する`learn`、モデルのスコアを確認する`score`の4つのバイナリがある。`generate`は各局面を指定したevaluatorで再評価し、mateを`1`、nomateを`0`とする。学習用ファイルはworktree内の`nnue_training/work/`に置き、repositoryにはcommitしない。

ファイル形式の詳細は[`format.md`](format.md)にまとめてある。

## 使い方

```sh
# 学習用ファイルを置くworktree内のディレクトリを作る
mkdir -p nnue_training/work

# ベンチマーク問題を実行し、検索結果をJSONLに保存する
cargo run --release -p benchmark_harness -- run --strict --move-ordering=nnue-fixture --revision=fixture benchmark/issue16-ordering.jsonl > nnue_training/work/benchmark-results.jsonl

# ベンチマーク結果から学習例を生成する。左右反転と0〜2手先の局面も追加する
cargo run --release -p nnue_training --bin generate -- --positions benchmark/issue16-ordering.jsonl --results nnue_training/work/benchmark-results.jsonl --output nnue_training/work/nnue-examples.jsonl --evaluator=eval --mirror --plies=2

# 学習開始時点の空の仮置きNNUEモデルを作る
cargo run --release -p nnue_training --bin init -- --output nnue_training/work/nnue-initial.nnue

# 学習開始モデルを入力し、学習例からランタイム形式のモデルを学習して保存する
cargo run --release -p nnue_training --bin learn -- --model nnue_training/work/nnue-initial.nnue --examples nnue_training/work/nnue-examples.jsonl --output nnue_training/work/nnue-model.nnue

# 学習例とテスト例を分け、epochごとに両方のlossを表示する
cargo run --release -p nnue_training --bin learn -- --model nnue_training/work/nnue-initial.nnue --examples nnue_training/work/nnue-train.jsonl --test-examples nnue_training/work/nnue-test.jsonl --output nnue_training/work/nnue-model.nnue

# モデルで各学習例を採点し、集計結果を標準出力に表示する
cargo run --release -p nnue_training --bin score -- --model nnue_training/work/nnue-model.nnue --examples nnue_training/work/nnue-examples.jsonl

# モデルで各学習例を採点し、個別の結果をJSONLファイルに保存する
cargo run --release -p nnue_training --bin score -- --model nnue_training/work/nnue-model.nnue --examples nnue_training/work/nnue-examples.jsonl --output-file nnue_training/work/nnue-scores.jsonl
```

`learn`の入力モデルは、学習開始時点の重みを指定する。`init`は学習開始用の空の仮置きモデルを作る。現在の`init`と`learn`は`512 -> 32 -> 32 -> 1`の`NNUE-FIXTURE 1`モデルを使い、solverは`mate_solver::nnue::NnueScorer::from_model`で読み込む。学習用の依存関係は独立した`nnue_training` crateに分離してあり、solverのランタイム依存関係には含まれない。

`learn`は学習例に記録された局面のposition featuresだけを入力にして、ラベル付き例を固定seedでepochごとにシャッフルしてオンラインSGDする。デフォルトのepoch数は10で、`--epochs=N`で変更できる。epochごとにweighted binary cross-entropyの平均lossを標準出力へ出す。出力にsigmoidを置いた勾配を、ReLUを挟む全ての層（入力重み、2つのhidden層、出力層）へ逆伝播し、最後に固定小数点の整数重みへ丸める。正例にはクラス重み2を掛ける。lossはlogitから数値的に安定な式で計算し、飽和した誤予測にも勾配を残す。
`--learning-rate=0.01`（デフォルト）は入力・hidden・出力の相対学習率10/1/1への共通倍率。出力biasはlogit単位で更新する。保存時は各重み行列を32倍、biasを対応する累積倍率で整数化し、`output_shift=20`でスコアのスケールを戻す。
`--checkpoint-dir=<新しいディレクトリ>`を指定すると、浮動小数点の学習状態を維持したまま各epochの整数モデルを`epoch001.nnue`等に保存する。同名checkpointは上書きしない。表示lossは整数化前なので、実際に使うモデルは`score`と探索ベンチマークでも検証する。整数モデルからの学習再開は可能だが、整数化で失われた小数は復元できない。
`--epochs=0`は受け付けない。
各epochのlossは`epoch 1/10: loss=...`の形式で標準出力へ出る。
`--test-examples=<path>`を指定すると、そのファイルは重みを更新せず評価だけに使われ、各epochで`train_loss=... test_loss=...`を表示する。未指定時は従来どおり`loss=...`だけを表示する。`--limit=N`を指定した場合は学習例とテスト例の両方を先頭N件に制限する。

`--mirror`はSFENを左右対称に変換した例を追加する。`--plies=N`は0手先からN手先まで各位置を生成し、各位置でevaluatorを再実行してmate/nomateのlabelを付け、元のID、変換方法、進めた手数を記録する。偶数のオフセットでは攻め方、奇数のオフセットでは玉方の局面を生成する。各局面の探索はデフォルトで60秒の生成期限を共有し、`--timeout-ms=<ms>`で変更できる。`--max-positions=<n>`を指定すると、各派生局面をDF-PNで探索する時の局面数を制限し、その局面を未解決として次へ進む。いずれかの期限に達した場合は完了済みの部分結果を書き出す。
`prepare_yaneuraou`は約5秒ごとに、現在のファイル、処理済み元局面数、生成例数、探索局面数、経過時間を標準エラー出力へ表示する。時間制限はrawデータのサンプリング中とDF-PN探索中の両方で確認し、`--max-positions`は各DF-PN探索に対して適用する。表示する`positions_inspected`は全探索の累計値。

`score --output-file=<path>`は各学習例の`id`、局面、label、raw score、sigmoid probability、変換方法、ply offsetを指定したファイルへJSONLで出力する。未指定時は集計結果だけを標準出力に出す。

## YaneuraOu詰将棋データセット

取得から学習、test lossの確認、solverのベンチマークまでの手順は[`yaneuraou-learning.md`](yaneuraou-learning.md)にまとめてある。

やねうら王公式の[詰将棋500万問](https://yaneuraou.yaneu.com/2020/12/25/christmas-present/)から`mate3.sfen`、`mate5.sfen`、`mate7.sfen`、`mate9.sfen`、`mate11.sfen`を取得し、`nnue_training/work/yaneuraou/`に置く。rawデータはrepositoryにcommitしない。元局面は配布元の詰み保証を使って`label=1`とし、派生局面はDF-PNの確定した証明数で再判定する。探索期限・局面数制限・証明数のしきい値による未確定例は出力しない。

まず各手数から5万局面ずつ取り、正例だけに偏らないようにする。

```sh
cargo run --release -p nnue_training --bin prepare_yaneuraou -- \
  --input-dir nnue_training/work/yaneuraou \
  --output nnue_training/work/yaneuraou-examples.jsonl \
  --samples-per-file 50000 \
  --negatives-per-position 2 \
  --plies 3 \
  --root-role attacker \
  --mirror \
  --timeout-ms 60000 \
  --max-positions 1000
```

YaneuraOuの詰将棋SFENは手番側が詰ませる攻め方の局面なので、`--root-role attacker`を指定する（デフォルト）。攻め方の派生には`all_checks()`、玉方の派生には合法手を使う。`--seed=<n>`でサンプリングと派生手を固定できる。`--max-positions=<n>`を併用すると、各派生局面のDF-PN探索をn局面で打ち切り、その例を出力せず次へ進む。生成全体の時間上限は`--timeout-ms`で指定する。生成したJSONLは通常の`learn`と`score`に渡せる。

既存の教師データを再検証する場合は以下を使う。入力を変更せず、DF-PNで確定した例だけを新規ファイルに保存し、修正件数と未確定件数を表示する。探索しきい値は10、各局面の上限は20000局面。未確定は不詰みを意味しない。

```sh
cargo run --release --locked -p nnue_training --bin audit_examples -- \
  nnue_training/work/examples.jsonl nnue_training/work/examples-audited.jsonl
```

### 特徴量の互換性

現在のモデルには `feature_version 5` が必須（3・4は比較実験で使用）。守備側が後手になるよう、必要に応じて盤面を180度回転し、駒・持ち駒・手番の先後を交換する。さらに守備玉が1〜5筋に来るよう左右反転する。玉が5筋にいる場合や玉がない場合は、盤面の辞書順で左右の向きを決める。

玉の絶対位置と各駒の相対座標は、この正規化後の座標で表す。玉がない場合は正規化後の絶対座標を使う。左右反転や回転・先後交換で対応する局面は同じ特徴量・評価値になる。攻め方／守り方の役割は維持する。

学習用とテスト用を分ける際は、元のSFENだけでなく、左右・先後の対称変換で一致する局面も分割をまたがないよう確認すること。

旧モデルは学習・推論とも読み込み時に拒否する。`init` で初期モデルを作り直して再学習すること。SFENを持つ既存の教師データは再利用でき、この変更のための再生成は不要。

## 兄弟局面の順位学習（比較実験）

`learn --sibling-ranking` は従来の分類学習に加え、同じ `parent_id` の正例・負例のスコア差を学習する。各epochで、両ラベルを持つ親から1組ずつ選ぶ（各ラベル内をepoch順に循環）。損失は `softplus(-(score_mate - score_nomate) / logit_scale)`、重みは1。両側の勾配を更新前の同じ重みで計算し、差で相殺される出力biasは更新しない。攻め方・守り方ともスコアは攻め方の詰みを表し、守り方の探索順序で反転する。フラグを付けなければ分類学習のみ。

比較には、子局面だけでなく親と候補手を対応付けた教師データが必要。`prepare_siblings` は各親から最大16候補を決定的に選び、子ごとに置換表を初期化して再探索する。探索上限2000局面・証明数しきい値10で未確定の子は `label: null` として残し、学習時に除外する。入力の既存ラベルは流用しない。

```sh
cargo build --release --locked -p nnue_training --bins -p benchmark_harness

# INPUTは既存の教師JSONL。攻め方・守り方の両方の親局面を含むものを使う。
INPUT=nnue_training/work/parent-candidates.jsonl
RUN=nnue_training/work/sibling-ranking
mkdir -p "$RUN"
./target/release/prepare_siblings "$INPUT" "$RUN/groups.jsonl" 20000 \
  > "$RUN/generate.stdout" 2> "$RUN/generate.log"
ruby nnue_training/compare_sibling_ranking.rb "$RUN/groups.jsonl" "$RUN/comparison" \
  > "$RUN/run.log" 2>&1
```

生成JSONLと比較先フォルダは新規の名前を使う。比較スクリプトはsource_idと正規化済み特徴量の連結成分を単位に、固定seedで学習60%・検証20%・最終テスト20%へ分割する。学習は各手番最大5000例、合計最大10000例。兄弟グループを途中で切らず、同じ初期モデルから両方式を10 epochs実行する。各epochの整数モデルで学習・検証lossと各32親局面の探索を測り、両探索の誤答数・制限到達数を優先し、初期モデルに対するDF-PNとevalの探索局面数比の最大値、比の合計、epochの昇順でモデルを選ぶ。未学習のepoch 0も候補に含む。最終テストは選択後にのみ実行し、両方式と未学習モデルの実行順を交互にして3回測定する。

通常の順位比較では、学習・検証は各32親（詰み16・不詰み16）、最終テストは128親（各64）を使う。詰みは詰む子が少なくとも1つ確定した攻め方の親、不詰みは全合法候補を生成・判定できた親から固定seedで抽出する。件数不足なら学習前に停止する。低い探索しきい値で確定できる局面に偏るため、難しい未確定局面まで一般化しない。

`comparison/metrics.json` に全epochの整数モデルのloss・探索結果・選択epoch、`comparison/commands.sh` に実行コマンド、`comparison/split-audit.json` に分割と重複検査、`comparison/manifest.json` に条件とSHA-384を保存する。各方式の `train.log` にある `test_loss` は**モデル選択用の検証データ**の浮動小数点lossであり、最終テストでも整数化後のlossでもない。

### 探索コストによる順位学習

`learn --cost-ranking` は、分類学習に加えて、同じ親・同じ結果の候補間で探索コストの順位を学習する。`--sibling-ranking` との同時指定はできない。

- 攻め方の親では、詰む子のうち探索数が少ないものを高スコアにする。
- 守り方の親では、逃れる子のうち探索数が少ないものを低スコアにする。
- 各親で最小・最大コストの1組を使い、コスト差が2倍未満なら除外する。全候補を証明する必要がある結果（攻め方の不詰み、守り方の詰み）ではコスト順位の教師を作らない。

`prepare_siblings` が記録する `search_positions` は、子ごとに独立して既存手順序で探索したときの局面数。実際の親探索のコストを保証する値ではない。未確定の子は従来どおり除外する。コストを記録する前に生成した兄弟データは、再生成が必要。

生成後、比較コマンドの末尾に `cost` を付ける。

```sh
ruby nnue_training/compare_sibling_ranking.rb "$RUN/groups.jsonl" "$RUN/comparison" cost \
  > "$RUN/run.log" 2>&1
```

この比較では詰み側を「詰む候補が複数あり、その証明コストに2倍以上の差がある攻め方の親」から選ぶ。不詰み側の抽出と件数は通常の順位比較と同じ。通常の兄弟順位実験とは異なる母集団なので、別実験間の探索数を直接比べない。`metrics.json` の `pair_accuracy` はコスト教師に対する順位正解率（同点は0.5）になる。出力スコアには分類と探索コストの両方が影響するため、sigmoid値を校正済みの詰み確率とみなさない。

### 学習と実験の監査

探索では攻め方・守り方の両方を評価する。攻め方の親だけから子を生成すると、教師が守り方だけになる。
比較スクリプトは各分割について `attacker/0`・`attacker/1`・`defender/0`・`defender/1` の件数を記録し、
いずれかが欠けていれば学習前に停止する。`metrics.json` の `per_role` で役割別loss・正解率も確認する。
これは最低限の網羅性検査で、分布の十分さや汎化性能を保証するものではない。

数値微分による分類SGD更新の確認は通常の `learn` 単体テストに含まれる。
実モデルと教師データの監査は、リポジトリルートから次のように実行する。
Cargoのテストはcrateディレクトリで動くため、環境変数には絶対パスを渡す。

```sh
NNUE_AUDIT_MODEL="$PWD/nnue-trained.nnue" \
NNUE_AUDIT_EXAMPLES="$PWD/nnue_training/work/train.jsonl" \
  cargo test --release --locked -p nnue_training --bin learn audit_ -- --ignored --nocapture
```

推論監査は先頭512例について、埋め込みを事前投影しない128-bit整数の参照計算と、通常評価・差分評価を照合する。
教師監査は各役割・ラベルから最大64例ずつ取り、DF-PNと置換表を使わないAND/OR探索で確認する。
深さ5・探索5000局面以内で判定できない例は未確定として報告し、正しいとはみなさない。
この検査で矛盾がなくても、全局面の正しさが証明されたわけではない。

### 両手番の分類学習をやり直す

再生成した両手番の兄弟データに対して、末尾に `classification` を指定する。

```sh
ruby nnue_training/compare_sibling_ranking.rb "$RUN/groups.jsonl" "$RUN/classification" classification \
  > "$RUN/run.log" 2>&1
```

このモードは順位学習を無効にし、学習10000例（役割×ラベルの4区分を各2500例）、
検証・最終テスト各4000例（各区分1000例）を固定する。
source_idと対称性を正規化した特徴量による分割を先に行い、分割内の同一特徴量は重複除去する。
同一特徴量のラベルが矛盾する場合や必要件数が不足する場合は停止する。
分類用の抽出では兄弟を間引くので、順位指標は抽出後に残った組についてのみ計算される。
10 epochsを一続きで学習し、各epochの保存済み整数モデルで役割別loss・正解率と
学習・検証各32親の探索性能を測る。モデル選択は検証の役割別weighted BCEの平均を最小化し、同値なら早いepochを選ぶ。
最終テストは選択後に一度だけ評価し、選択モデルと未学習モデルの探索を32親で交互に3回測る。
探索の対象は両ラベルの子を持つ攻め方の親で、全問が詰み。分類のラベル比率も人工的に均等化しており、
実際の探索中の分布や詰み確率の校正を保証するものではない。

旧手順の `--root-role defender` で作ったYaneuraOu教師データは、元局面の役割と詰み保証の対応が誤っているため再生成が必要。攻め方の候補は王手だけを使い、玉方番なのに王手されていない元局面は拒否する。

`learn --ranking-only` は `--sibling-ranking` または `--cost-ranking` と併用し、分類更新を行わず順位だけを学習する実験用指定。分類lossは診断用に表示されるが最適化対象ではなく、出力を校正済みの詰み確率と解釈しない。

`prepare_siblings INPUT OUTPUT MAX_PARENTS --expand-one-ply` は、各入力親に加え、生成した子も一度だけ親として展開する。未確定の子も展開対象に含め、両手番の教師を確保する。出力のラベルは各探索で確定したものだけを採用する。入力の玉方が王手されていない場合は拒否する。
