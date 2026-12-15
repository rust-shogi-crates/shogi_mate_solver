# ペア計測

ワークスペースのルートで比較元の実行ファイルを保存し、変更後に同じ局面で測ります。

```sh
cargo build --release --locked -p benchmark_harness
cp target/release/benchmark_harness target/base

# 変更後
cargo run --release --locked -p benchmark_harness -- paired target/base target/paired benchmark/*.jsonl
```

`--pairs=N` で測定回数を指定できます。通常版と NNUE 版のそれぞれで先行回数を揃え、順序をランダムにします。奇数なら余分な先行をランダムに割り当てます。ローカルでは両方に同じ同梱モデルを使います。CI では `--base-model=PATH` で比較元のモデルを指定します。

表の時間は各回の探索時間の中央値です。合計は各回で DF-PN と Eval を足してから中央値を取ります。モデル読み込みと Eval の事前探索は含みません。入力は ID 単位で集計し、同じ局面でも ID が異なれば別々に数えます。

短縮率はペアごとに `100 × (1 − Current / Base)` を求めます。SD は標本標準偏差（ポイント）、95% CI は符号検定による中央値の信頼区間です。区間が 0 を含む場合、差の方向は判断できません。行間の多重比較補正はありません。算出できない値は「—」で示します。

CI の成果物には各回の JSONL、先行順（0 が Base、1 が Current）、集計表を保存します。従来の HTML と比較 JSONL は NNUE の最初のペアです。誤答、探索上限到達、結果の欠落で計測は失敗します。速度差は合否に使いません。
