# mate_solver

mate_solver ==> 詰将棋を解く (SFEN 文字列を標準入力から 1 行、または `--sfen=<SFEN>` で与える)
-  `--verbose` ==> 詳細な情報 (探索ノード数・実行時間など) を出力
-  `--stats` ==> 探索終了時に調べた局面数を標準エラーへ出力（DF-PN/eval 別の内訳も表示）。外部engine指定時は使えない
-  `--output=json` ==> 今風に JSON で出力
-  `--move-format=traditional|official|kif|usi|csa` ==> 手の表示方法を変える
-  `--move-ordering=current|fixture|nnue-fixture|nnue-model` ==> 手の順序付け方式を選ぶ。`nnue-model` では `--nnue-model=<path>` でモデルを指定する
-  `--max-positions=<n>` ==> 1問のsolver実行全体で調べる局面数の上限。上限に達して解が確定しなければエラー終了する。外部engine指定時は使えない
-  `--sfen=<SFEN>` ==> 探索する局面を指定する。省略時は標準入力から読む

実行例
```
cargo run --bin mate_solver -- --verbose <<<"5kgnl/9/4+B1pp1/8p/9/9/9/9/9 b 2S2rb3g2s3n3l15p 1"
```

学習済みモデルを使う場合は、モデルをworktree内に置いて明示的に指定する。

```sh
cargo run --release -p shogi_mate_solver -- --move-ordering=nnue-model --nnue-model=nnue_training/work/nnue-model.nnue <<<"5kgnl/9/4+B1pp1/8p/9/9/9/9/9 b 2S2rb3g2s3n3l15p 1"
cargo run --release -p shogi_mate_solver -- --max-positions=10000 <<<"5kgnl/9/4+B1pp1/8p/9/9/9/9/9 b 2S2rb3g2s3n3l15p 1"
```

WASMなどのlibrary利用では、fetchしたモデルをCLIのファイルパスではなく、公開APIへ直接渡す。UTF-8のモデル文字列には`mate_solver::search_with_model`、`.nnue`のbytesには`mate_solver::search_with_model_bytes`を使う。どちらも`NnueScorer::from_model`でモデルを検証し、読み込み失敗を`Result`で返す。既存の`mate_solver::search`はデフォルトのmove orderingを使う。

# to_sfen
to_sfen problem.kif ==> KIF ファイルを sfen に出力
- 与えられたファイルが初期局面から始まっている場合は最終局面を、そうでなければ開始局面を返す。

to_sfen URL ==> URL に書かれている将棋の盤面に対して同じことを行う

実行例
```
cargo run --bin to_sfen https://www.shogi.or.jp/tsume_shogi/mynavi/201812145_1.html
```

# benchmark_harness

[ペア計測と結果の読み方](benchmark_harness/README.md)

benchmark_harness は JSONL の局面リストを読み、df-pn と eval の結果を JSONL で標準出力に出す。

入力は 1 行 1 オブジェクト:
```
{"id":"mate5","sfen":"3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1","expected":"mate"}
```

- `id` は省略可。省略時は `<path>:<line>` を使う。
- `expected` は `mate` または `nomate`。`--strict` では必須。
- `expected_plies` は詰み手数を確認したい場合だけ指定する。
- `--max-positions=<n>` はevaluatorごとの探索上限（evalは事前のDF-PNとeval探索を合算）。上限到達時は `resolution: "limit_reached"`、`correct: null` になる。

実行例:
```
cargo run --release -p benchmark_harness -- run --strict --revision=current benchmark/issue13-ci.jsonl
cargo run --release -p benchmark_harness -- run --strict --revision=current benchmark/issue16-ordering.jsonl
cargo run --release -p benchmark_harness -- run --strict --max-positions=10000 --revision=current benchmark/issue16-ordering.jsonl
```

学習済みモデルの比較では、`--move-ordering=nnue-model` と
`--nnue-model=<path>` を両方指定する。

`run` の結果には、手の順序付けを評価するためのフィールドを含む:

- `root_chosen_move_rank`: ルートで実際に選ばれた、または df-pn で証明された手が、現在の順序付けで何番目だったか。0 なら最初の候補。
- `root_first_candidate_chosen`: `root_chosen_move_rank == 0` の簡易指標。良い順序付けではこの割合が上がる。
- `root_candidate_moves`: ルートで生成された候補手数。これは文脈情報であり、単独では順序付け品質を表さない。
- `eval_positions_inspected`: eval 探索だけで調べた局面数。
- `df_pn_positions_inspected`: eval 探索中の df-pn 呼び出しで調べた局面数。

`benchmark/issue16-ordering.jsonl` は、順序付け評価用の小さな代表 fixture。局面は既存の solver tests と `benchmark/issue13-ci.jsonl` から採った。`ordering-mate5-multi-candidate` と `ordering-mate9-longer` は repo 内 test comment が `shogi-mate-problems` の `2022-05-18` を参照している。`ordering-df-pn-mate` は `2022-05-19/dpm.psn` を参照している。`ordering-mate3-short` と `ordering-nomate-rook-hand-empty-board` は repo 内の local/synthetic fixture。

`mate_solver::search` が返す branch 情報は、将来の NNUE で `Position -> mate probability` を学習するための mate/no-mate ラベル候補として使える。ただし、この benchmark harness は学習データ exporter ではなく、PR2 では root の順序付け品質と探索量を測る。

比較例:
```
cargo run -p benchmark_harness -- compare --base benchmark-base.jsonl --current benchmark-current.jsonl --html benchmark-report.html
```

`compare` の `ratio` は `current_elapsed_ms / base_elapsed_ms`。1.0 未満なら current の方が速い。比較結果には `mean`, `median`, `stddev`, `p90`, `p95`, `p99` を含む。df-pn の `proof_number` と `disproof_number` は実装中の phi/delta に対応する。順序付け品質は `root_chosen_move_rank`、`root_first_candidate_chosen`、および `root_chosen_move_rank / root_candidate_moves` の平均で見る。`root_candidate_moves` 自体は探索局面の文脈情報なので、base/current の良し悪し比較には使わない。base/current の片方にしかない result は `type: "warning"` として出力し、共通 result だけを比較する。ただし current 側の `correct: false` は、base に対応 result がなくても失敗として扱う。

`--html` を指定すると、同じ統計を人間が読みやすい HTML レポートにも出力する。

エラーも同じ JSONL ストリームに出力される。CI では標準出力を `benchmark-base.jsonl`, `benchmark-current.jsonl`, `benchmark-comparison.jsonl` にリダイレクトし、`benchmark-report.html` と一緒に artifacts として保存する。

### DF-PNの分類をまたぐNNUE順序付け

`--move-ordering=nnue-model` は、DF-PNの通常移動・駒打ち種類の優先順位を外し、子局面のNNUEスコアで候補全体を並べる。攻め方は高い順、守り方は低い順。同点は入力順を維持する。デフォルトの `current` は変更しない。

最短手順探索側の置換表の優先順位は従来どおり。最短手順探索から呼ばれるDF-PNには新方式が適用される。モデル形式や重みは変わらず、再学習は不要。

```bash
cargo run --release --locked -p benchmark_harness -- run \
  --move-ordering=nnue-model \
  --nnue-model=nnue-trained.nnue \
  --max-positions=20000 benchmark/issue16-ordering.jsonl
```

### NNUE順位と生成順の補間（実験用）

`mate_solver` と `benchmark_harness run` の `--move-ordering=nnue-model` に
`--nnue-ordering-strength=0..100` を追加できる。省略時は100で、従来のNNUE順と同じ。
0はNNUEで並べ替えず合法手の生成順を維持する。これは通常移動・駒打ちの分類を優先する
`--move-ordering=current` とは異なる。0でもモデル指定は必要だが、候補のNNUE採点は省略する。

中間値は、`(100 - strength) × 生成順の順位 + strength × NNUE順位` が小さい順。
同点は生成順を維持する。NNUE順位は攻め方・守り方に応じた向きで計算するため、
モデルのスコアの尺度には依存しない。evalでは置換表の優先順位を保ち、同じ優先度の候補内で補間する。

```sh
./target/release/benchmark_harness run \
  --move-ordering=nnue-model --nnue-model="$MODEL" \
  --nnue-ordering-strength=25 --max-positions=20000 "$POSITIONS"
```

補間率の比較には、既存の `prepare_siblings` で生成した兄弟局面JSONLを使う。
`compare_rank_prior.rb` は元局面・正規化済み特徴量の連結成分で検証と最終テストを分け、
詰み・不詰みを半数ずつ選ぶ。親の詰みは既知の詰む子から、不詰みは全合法候補が確定して不詰みの場合だけ採用する。

```sh
ruby nnue_training/compare_rank_prior.rb "$GROUPS" "$MODEL" "$NEW_RESULT_DIR"
```

検証256局面で生成順の基準と5・10・25・50・75・100を測る。両探索の誤答数・制限到達数を優先し、
DF-PNとevalの基準に対する探索数比の最大値、比の合計、率、モデルIDの順で選ぶ。
その後、選択条件・生成順・選択モデルの100を最終テスト512局面で各5回比較する。
第2引数にフォルダを渡すと、その下の `**/checkpoints/epoch*.nnue` を候補にできる。再学習はしない。
結果、コマンド、分割検査、SHA-384、実行時のバイナリ・モデル・スクリプトを結果フォルダに保存する。
生成する元データはモデルの学習データとも分けること。このスクリプト単体では学習データとの重複を確認しない。

# nnue_training

詳細は [`nnue_training/README.md`](nnue_training/README.md) を参照。

### 応手数を優先する手順序（実験用）

`--move-ordering=nnue-model` に `--nnue-reply-count-prior` を加えると、候補を指した後の合法応手数が少ない手を優先し、同数の候補をNNUEで並べる。攻撃側の候補には玉方の合法応手数、守備側の候補には攻め方の王手数を使う。evalの置換表による優先順位は維持する。`--nnue-ordering-strength=0` を併用すればNNUEを計算せず、応手数が同じなら生成順にする。候補が1手なら手順序評価を省略する。

`compare_rank_prior.rb` の末尾に `reply-count` を付けるとこの方式を比較する。生成順の基準は応手数優先も無効にし、候補側は0も含めて比較する。追加の手生成が必要なので、探索局面数の減少だけで高速化と判断せず、時間も確認する。通常のデフォルトは変更しない。

### NNUE評価値のメモ化

NNUEによる手順序評価は、DfPn / Eval と共通の4エントリー式置換表 `Tt` に
子局面の評価値を保存する。局面ハッシュ（手番を含む）に加えて攻め方・守り方の役割を照合する。
ヒット時は特徴量とNNUEの計算を省略する。

表は `NnueScorer` から独立した `tt::NnueTable` として探索側が所有し、
探索・手順序関数に `&mut NnueTable` を渡す。DfPn・Eval・解答手順復元で同じ表を再利用できる。
同期ロックは使わない。同じ表でモデルを切り替える場合は、呼び出し側で `clear()` するか作り直す。
特徴量を直接渡す `NnueScorer::score` はメモ化しない。

CLI・ライブラリ・ベンチマークでは、それぞれの DfPn・Eval と同じバケット数を初回評価時に確保する。
`NnueTable::new(size)` でバケット数を指定でき、0で無効化する。
非ゼロ値は2以上の2のべき乗で指定する。ベンチマークでは `--nnue-cache-size=0` で無効化できる。
各局面・各evaluatorで表を作り直し、Eval内部では事前DF-PNと最短手順探索で共有する。

2026-12-04のローカル測定（release、同梱 `nnue-trained.nnue`、strength=100、
探索上限20000、`issue13-ci.jsonl` と `issue16-ordering.jsonl` の7件・5種類）:
Mutex版 `4f27a28`、可変参照版、キャッシュ無効を交互に各5回実行した。
全条件とも1手詰めroutineを含む。各回の7件合計時間の中央値は次の通り。

| 探索 | Mutex版 | 可変参照版 | キャッシュ無効 |
| --- | ---: | ---: | ---: |
| DF-PN | 23.10 ms | 23.31 ms | 29.89 ms |
| Eval | 88.10 ms | 88.78 ms | 98.05 ms |

可変参照版はキャッシュ無効よりDF-PNで22.0%、Evalで9.5%短縮した。
Mutex版との差は1%未満で、この測定ではロック除去自体による高速化は確認できない。
時間以外の全resultフィールドは全条件・全反復で一致し、全件正答・制限到達なし。
Eval時間は既存harnessの定義どおり事前DF-PNを含まない。モデル読み込み時間も含まない。
小規模fixtureでの結果であり、大きな実戦局面群で同じ改善率になるかは未検証。

## 1手詰め routine

`mate_solver::one_move_mate::one_move_mate_routine(&position, &checks)` は、
`PositionWrapper::all_checks()` が生成した王手一覧を再利用し、合法な1手詰めを返す。
玉の逃げ、盤上の応手、射線上の合駒を調べ、応手が見つかった時点で候補を棄却する。
打ち歩詰めは除外し、離れた王手、開き王手、両王手、逆王手も扱う。
df-pn の攻め方ノードで初期の証明数・反証数 `(1, 1)` を持つ場合に呼び出し、
詰みなら親と詰み直後の子を置換表に記録する。手数・余り駒を評価する eval 探索は
従来どおり候補を比較し、解答手順を復元する。

```sh
cargo test --release -p mate_solver one_move_mate
cargo test --release -p mate_solver benchmark_one_move_mate_routine -- --ignored --nocapture
cargo run --release -p benchmark_harness -- run --strict \
  benchmark/issue16-ordering.jsonl benchmark/one-move-mate.jsonl
```

検証内容は [単体テストのコメント](mate_solver/src/one_move_mate.rs) を参照。
乱数で作った局面との照合は `agrees_with_exhaustive_oracle_on_seeded_sparse_positions` に記載している。
