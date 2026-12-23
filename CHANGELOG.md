# Changelog

OpenKeito の変更履歴。Conventional Commits 1.0.0 のコミットをもとに書き、バージョンは SemVer 2.0.0 に従う。
バージョンの正は `Cargo.toml` の `[workspace.package]` の `version`。手順は `AGENTS.md` の「Versions and releases」を参照。

## Unreleased

## 0.39.2 (2026-12-24)

モデル形式は `"0.24"` のまま。スイッチング素子の判定と記録の不具合を直したパッチ版。既存 54 モデル（`examples/` 51 件と `benchmarks/models/` 3 件）の出力・警告・`benchmarks/work_counts.json` は 0.39.1 と変わらない。`events.csv` は、3 モデルの 9 件で切れたときの電流だけが変わる（時刻・素子・動作は同じ、#315）。直っていない既知の問題を最後の「残る限界」に書いた。

### Bug Fixes

* **core:** `switching: "interpolated"` で、ダイオード・サイリスタ・放電ギャップが切れたときに `events.csv` へ書く電流が、切れた瞬間の直前の電流でなく、試しに解いた先の時刻の電流になることがあった（#315）。電流の零点が格子点や電源の折れ点とほぼ重なり、解き直さずに切るときと、同じ瞬間に 2 回目の動作で切れるときに起きた。100 V・50 Hz・10 Ω の半波整流（50 µs）では、10 ms で切れた電流が 0 A でなく −0.157 A と書かれていた。確定した段の終わりに素子が持つ電流を書くようにし、同じ瞬間に続けて動いたときも、`controlled_switch` や格子点での動作と同じく、その瞬間より前の値とした。波形と切り替えの時刻は変わらず、既存 54 モデルの出力・`benchmarks/work_counts.json` はバイトまで同じ。`events.csv` は 3 モデル（`expression_logic`・`ideal_transformer_vcvs_cccs`・`pwm_inverters_8_divided`）の 9 件の電流だけが変わる。
* **core:** `switching: "interpolated"` で、零点を探して捨てた試しの値が、サイリスタの回復時間と警告 W271・W282・W331 の値に残ることがあった（#316）。捨てたときに戻すようにした。台形則で、動作の直後の区間を捨てるときなどに起きていた。
  - `turn_off_time_s` を指定したサイリスタが、一度も導通していないのに、順電圧でゲートなしに点弧することがあった（小さな回路で、漏れ 1.0e-4 A のはずが 10 A）。
  - 警告の値: **W271** の最大の電圧と電流（1 kV しか阻止していないダイオードに 11.7 kV の警告が出た）、同期機の **W282** の最大の空隙磁束、誘導機の **W331** の時刻。
  - 既存 54 モデルの出力・`events.csv`・警告・`benchmarks/work_counts.json` は変わらない。
* **core:** 大地から浮いた部分（浮遊容量だけで大地につながる二次側など）で条件数 κ が 1e11 を超えると、導通しているダイオード・サイリスタが電流の零点で切れず、1 刻み遅れて負の電流で切れていた（#313）。電流のしきい値 `ε_i` から条件数の項 `1e-14 κ` を外し、`max(1e-6 × 実行中の最大電流, 1e-12 A)` にした（電圧のしきい値は変えない）。κ が測る丸めは浮いた部分の共通の電位にあり、導通している素子の両端を一緒に動かすので、その電流には入らない。100 kV の一次の横の浮いた二次（各節点から大地へ 2e-15 F、10 µs、κ = 1.26e11・2.1e11）で、サイリスタが 2S-DIRK・台形則、`grid`・`interpolated`、分割した回路のどれでも、二次を接地した回路と同じ時刻に切れる（前は −1.6 A で 1 刻み遅れた）。`1e-14 κ ≤ 1e-6` では計算は前と同じで、既存 54 モデルの出力・`events.csv`・summary・`benchmarks/work_counts.json` はバイトまで同じ。設計判断は ADR 0013。
* **model, core:** 大地へ容量だけでつながる浮いた部分（浮遊容量のある浮いた二次側など）の共通の電位が、丸めで毎刻み漂い、容量が小さいと発散していた（#309）。主因は LU の解の丸めで、もう 1 つは行列の和の丸め（偽の ± コンダクタンス）。validate が部品から浮いた島（容量以外の部品で互いにつながり大地にはつながらない 2 節点以上の集まりで、中の最大のコンダクタンスが容量の C / time_step_s の 1e9 倍以上のもの。`transformer`・`three_phase_transformer` の巻線は巻線ごとにだけつなぐので、浮いた二次巻線は島になる）を見つけ、その島を含む部分だけ、要素が書いたままの行列の要素を因子とともに持ち、段の解ごとに倍精度の残差で改良する（新しい因子の最初の解で 2 回改良して 1 回の縮み（縮小率）を測り、以後は 1 回、縮小率が 1e-6 を超える因子では 2 回）。200 V の浮いた三角結線（1e-5 Ω・1 µH、各節点から大地へ 1e-12 F、10 µs）で 20 ms の共通の電位（厳密には 0）が 1.2 V（2S-DIRK）・0.99 V（台形則）から 7.3e-7 V・1.4e-10 V になり、1 µs・2e-15 F の浮いた二次は 9.8e7 V への発散（W223）が止まり、`transformer` 0.2/0.2 kV の二次（0.1 Ω、両端から大地へ 2e-15 F）の 0.1 s の漂いは 0.23 V・0.28 V から 3.2e-3 V・2.0e-3 V になる。改良は誤差を何桁も減らすが、なくしはしない（限界に近いと残りが大きい。`docs/numerical-method.md`）。島を含む部分の計算時間は 1.8〜4.0 倍（1 回で 1.8 倍程度、2 回で 2.9〜4.0 倍）。島のないモデルは前とバイトまで同じで、既存 54 モデルの出力・`events.csv`・summary・`benchmarks/work_counts.json` は変わらない。大きな刻みで行列が特異になる（E200）件は直らない。設計判断は ADR 0012。
* **model:** 新しい警告 **W145**: 浮いた島の節点、容量の合計と C / time_step_s を知らせ、改良で誤差を減らすこと、電位が要らなければ大地への抵抗で改良が要らなくなること、長い刻みで E200 になりうることを hint で述べる。
* **core:** 大地から浮いた二次側（端子と大地の間がごく小さい浮遊容量だけ）のサイリスタが、順電圧とゲートがあっても警告なしに点弧しなかった（#309）。ダイオード・サイリスタ・ギャップの電圧のしきい値 `ε_v` の条件数の項 `1e-14 κ` を、回路全体の最大の電圧ではなく、その素子の端子の電位（今の解の `max(|V_a|, |V_b|)`）に掛けるようにした（`ε_v,e = max(1e-6 V_peak, 1e-14 κ max(|V_a|, |V_b|))`、電流のしきい値 `ε_i` は上の #313）。100 kV の一次の横の 5 V の浮いた二次（各節点から大地へ 2e-14 F、10 µs）で、サイリスタが 2S-DIRK・台形則、`grid`・`interpolated`、分割した回路のどれでもゲートの時刻に点弧し、二次を接地した回路と電流が最大値の 5e-11 以内で合う。`1e-14 κ ≤ 1e-6`（κ が 1e8 まで）では計算は前と同じで、既存 54 モデル（`examples/` 51 件と `benchmarks/models/` 3 件）の出力・`events.csv`・summary・`benchmarks/work_counts.json` は 0.39.1 とバイトまで同じ。設計判断は ADR 0011。
* **core:** 新しい警告 **W274**: ダイオードや点弧したサイリスタが、順電圧が `ε_v` を超えているのに、端子の電位の丸め（条件数の項）だけで 10 格子点続けて止められたときに、素子・最初の時刻・順電圧と 2 つのしきい値を知らせる（大地への抵抗、浮遊容量の増加、刻みの短縮をすすめる hint つき）。

### 残る限界

* **core:** `switching: "interpolated"` で、動作のあとのダイオード・サイリスタ・放電ギャップの状態を、少し先の時刻の電圧で決めるため、電圧がそのあいだに反転すると誤ることがある（以前からの問題、#318）。どちらも刻みを短くすると消える。
  - サイリスタが、逆電圧のうちにゲートが落ちたのに、そのあとの順電圧でゲートなしに導通することがある。このときは警告 **W270** が出る。上の #316 とは別の仕組みで、`turn_off_time_s` の指定がなくても起きる。
  - 放電ギャップが、放電の向きを誤り、電圧の零点で切れないことがある（台形則）。警告は出ない。
* **core:** 運転の途中でスイッチが開き、大地へ容量だけでつながる浮いた部分ができる回路では、その部分の共通の電位が警告なしに大きくずれることがある（以前からの問題、#310）。上の #309 の改良と **W145** は、t = 0 で浮いている部分だけが対象になる。変圧器と整流器の試験用の回路（20/0.6 kV、浮遊容量 1e-13 F、50 µs、2S-DIRK）では、動かないはずの電位が 20 ms で、素子のオン抵抗 1e-4 Ω で 225 V、1e-5 Ω で 2,710 V ずれた。

## 0.39.1 (2026-12-21)

モデル形式は `"0.24"` のまま。既存 54 モデル（`examples/` 51 件と `benchmarks/models/` 3 件）の出力・`events.csv`・`benchmarks/work_counts.json` は前の版と変わらない。

### Performance & Benchmarking

* **core, cli:** リアルタイム性能評価（実時間比 RTF と 1 刻み / 窓チャンクの壁時計時間分布）のための計測基盤を追加した。`openkeito-core` に静的ディスパッチの `StepObserver`（通常経路は `NoObserver` で単相化されホットループへのオーバーヘッド 0）および `#[doc(hidden)]` の `StepTimingRecord`・`Simulator::with_max_chunk`・`Simulator::run_with_step_observer` を導入し、既存公開 API・出力・`benchmarks/work_counts.json`・モデル形式 `"0.24"` を不変に保った。`openkeito-cli` に事前確保バッファと本番 `ResultFormat`（`none` / `binary` / `csv`）を使うベンチマーク例 `examples/realtime_bench.rs`（`required-features = ["native"]`）を、`scripts/realtime_eval.py` に 6 モデル種 × 5 刻み幅 × 出力 3 モードの自動評価・スモーク検証ハーネスを追加し、`crates/openkeito-core/tests/realtime_observer.rs` と `python/tests/test_realtime_eval.py` でビット一致・チャンク制御・ジェネレータ検証を固定した。

### Documentation

* **docs:** 全 6 モデル種 × 5 刻み幅（1, 5, 10, 20, 50 µs）× 出力 5 条件（`none` / OKBIN v1 / CSV、間引き 1・10）のリアルタイム性能実測結果を `docs/performance.md`（新節「Real-time performance: scale limits and per-step latency」）に追記した。主環境（Intel Core Ultra 9 285K・Windows 11 Pro ベアメタル・バランス電源プラン・P コア固定）と補助環境（AMD Ryzen 9 9900X・Linux 6.18 WSL2・物理コア固定）について、オフライン実時間比（`RTF <= 1.0`、窓チャンク L ≥ 2 含む）と毎刻み同期 HIL 基準（L = 1 固定）を分離して規模上限表・代表 1 刻み分布表（`median`・`mean`・`p99`・`p99.9`・`p99.99`・`steady max`・`all-step max`・`Chunk max`）・未確定/未達項目を正確に記録し、`NoObserver` の本番 CLI 一致と `StepObserver` 観測オーバーヘッド（+61.7 ns/step 等）、`stats.events` `Vec` 倍増再確保スパイク（32 台 PWM で最大 18.6–19.9 ms）、`OUTPUT_BATCH = 256` 同期 CSV 書出スパイク（`p99.9` 205–3,976 µs）、`threads: "auto"` 再探索影響（`p99.9` 最大 +62.7 %）、WSL2 仮想化テールジッタ、ハードリアルタイム（HIL）に必要な 7 領域、および再現コマンドを整理した。あわせて `docs/capabilities.md` の「What it cannot do yet」にハードリアルタイム / HIL 制約の 1 行とリンクを追記した。コード・`benchmarks/work_counts.json`・モデル形式 `"0.24"` は無変更。

## 0.39.0 (2026-12-20)

モデル形式を `"0.24"` に上げる（`inductor`・`coupled_rl` の `artificial_line`）。形式 `"0.23"` までの既存 53 モデル（`examples/` 50 件と `benchmarks/models/` 3 件）の出力・`events.csv`・`benchmarks/work_counts.json` の既存項目は変わらない（新しい代表例 `examples/artificial_line_two_area.json` の項目のみ `benchmarks/work_counts.json` に追加）。

### Features

* **model, core, cli, web:** 明示指定した直列インダクタンス枝（`inductor`・`coupled_rl`）を伝搬時間 1 刻み（`τ = h`, `Z_c = L/h`, 付加並列容量 `C = h^2/L`）の人工分布定数線路へ置換して回路を分割する `"artificial_line": true`（既定 `false`、形式 `"0.24"`）を追加した。多相 `coupled_rl` は `L = S Sᵀ`, `S⁻¹ R S⁻ᵀ = Q Λ Qᵀ` の合同同時対角化により任意の対称 `L ≻ 0, R ⪰ 0` でモード間抵抗結合誤差 0 とし（数値丸め誤差の微小負固有値のみ 0 クランプし、許容外の不定値抵抗行列は拒否）、既存 `BergeronLine`（`R/4 - R/2 - R/4`）へ展開して出力列名 `I(<name>)` / `U(<name>)`・`I(<name>.a)` / `U(<name>.a)` を保つ。明示指定の人工線路は `partitioning: "auto"` でも再結合対象から除外する。診断は必須近似警告 **W350**（1 刻み遅延・付加容量・自己共振 `1/(2πh)`・λ/4 共振 `1/(4h)`・`f ≤ 1/(50h)` で短絡インピーダンス誤差 `≤ 1%`・PWM 等の常時スイッチング系統では `switching_by_parts` が無効になる旨のヒント）、未分割警告 **W351**（`partitioning: "off"` や非分割並列経路）、抵抗過大警告 **W230**（`R_k > Z_{c,k}`）、不正使用エラー **E350**（シャント枝・`impedance_changes`・非零 `initial_current_a`・`initialization: "zero_state"`・分解失敗）、および DC 定常初期化拒否 **E184** を備え、`summary.json` の `solver.artificial_lines` に人工線路使用時のみ記録する（未使用モデルはキーごと省略）。代表例 `examples/artificial_line_two_area.json`（2 領域 66 kV 50 Hz 系統、定常差 `8.02e-6`・故障電圧差 `0.364 %`・1T/2T ビット一致）を追加し、`web/examples.json`（51 件）と `benchmarks/work_counts.json`（新規 1 件のみ追加）に同期した。Web UI も形式 `"0.24"` とフォーム編集に対応。設計判断は ADR 0010。

### Documentation

* **docs:** 設計判断 ADR 0010「明示指定の伝搬時間 1 刻み人工線路による回路分割」を追加し、`docs/adr/README.md`・`docs/model.md`（形式 `"0.24"`・`artificial_line` 仕様・診断表 `E350, W350–W351, W230`・`summary.json` の `solver.artificial_lines`）・`docs/numerical-method.md`（定式化・合同同時対角化・Bergeron 損失配置・`plain_step`/`step_parts` 関係・適用限界）・`docs/capabilities.md`・`docs/performance.md`（`ring_100_pi` 2.17× / `ring_300_pi` 2.64×・2 領域 AC 系統・8 台 PWM インバータでの逆効果 9.6× 悪化の実測表）・`README.md`・`web/README.md`・`crates/openkeito-wasm/README.md`・`python/openkeito/_version.py` の版コメントを更新した。

## 0.38.0 (2026-12-20)

モデル形式は `"0.23"` のまま。既存 53 モデル（`examples/` 50 件と `benchmarks/models/` 3 件）のうち 52 件は出力・`events.csv` とも前の版とバイトまで同じ。`benchmarks/models/pwm_inverters_8_divided.json`（10 µs）のみ部分ごとのピーク・条件数保持（ADR 0009）に伴う微小差があり、`benchmarks/work_counts.json` は同モデルと `capacitor_bank_sync`（`steps_with_actions` のみ 6000 → 967）を更新した。

### Performance Improvements

* **core:** 分割回路で部分ごとに開閉を解くとき、ダイオードや制御信号の読出しを持たない回路では `bergeron_line` の両端分離履歴を初期生成せず単一履歴で保持し、動作刻みで必要になったときだけ遅延生成して `keep + 2` 刻み連続で同期したあとに再統合するようにした。全例題・ベンチマークモデルの出力と `benchmarks/work_counts.json` は変更前とバイトまで同じ。
* **core:** 分割回路で部分ごとに開閉を解くとき、格子点で動作しうる要素（ダイオード・時刻動作要素・制御信号読出し・減衰監視中のギャップ）を持たない受動部分の `grid_point` 走査と並列ディスパッチを省略し、静かな刻みの判定および定期刻み係数の復帰も能動部分リストで処理するようにした。全例題・ベンチマークモデルの出力と `benchmarks/work_counts.json` は変更前とバイトまで同じ。
* **core:** `Element::watching_events` と `Element::always_watching_events` を導入し、電流零点遮断・電圧零点投入の `switch` や電流零点除去の `fault` が実際に零点を待ち受けている刻みだけゼロ交差探索を行うようにした（ダイオード・サイリスタ・ギャップ付き避雷器は常時監視のまま O(1) で判定）。待ち状態でない静かな刻みでは `interpolated` でも部分ごと・全体とも `plain_step` を通る。全例題・ベンチマークモデルの出力は変更前とバイトまで同じで、`benchmarks/work_counts.json` は `capacitor_bank_sync` の `steps_with_actions` のみ 6000 → 967（実際に電圧零点待ちの刻み数）に更新した。
* **core:** 分割回路で部分ごとに開閉瞬時を探索するとき、各部分の開閉要素が参照する制御信号の後方依存閉包だけから部分プレビュー計画（`PartPreview`）と搬送波頂点集合を組み立て、二分法での制御先読みおよび頂点列挙を自部分に必要なブロックだけに絞るようにした（外部コントローラの信号上書き等がある場合は自動で全制御ブロックの先読みへフォールバックする）。全例題・ベンチマークモデルの出力と `benchmarks/work_counts.json` は変更前とバイトまで同じ。
* **core:** 分割回路で部分ごとに開閉を解くとき、並列実行時の `Mutex` を部分単位からスレッド群単位（単一部分の群はインライン保持）へ集約してロックと割り当てを減らし、さらに `switching: "grid"` かつ複数スレッドでは直近 64 刻みの動作率が 50% 以上のときに限り格子点処理と刻みの残りを 1 回の受け渡しへ統合するようにした（動作の稀な `grid` 系統では従来どおり `plain_step` に留まる）。全例題・ベンチマークモデルの出力と `benchmarks/work_counts.json` は変更前とバイトまで同じ。
* **core:** 分割回路で部分ごとに開閉を解くとき、ダイオード整合判定の閾値に使うピーク電圧・電流（`PartState::run_peaks`）と最小分割幅 `min_part`・動作時刻許容に使う定期刻み行列の条件数（`PartState::regular_condition`）を回路全体共有から部分ごとの独立保持へ改めた（静かな刻みの `plain_step` でも部分ごとに更新し、サマリ用の回路全体集約値と `t = 0+` の全体初期化・非分割実行は従来どおり維持）。他部分の電圧・電流スケールや条件数の影響を受けなくなり、スレッド数（1/2/4/8）・部分順序によらず完全ビット一致を保つ。既存 53 モデルのうち 52 件は出力・`events.csv` とも変更前とバイトまで同じで、`benchmarks/models/pwm_inverters_8_divided.json`（10 µs）のみ微小差（`V(b4.b)` 最大 1.81 V、列最大比 4.41e-3・全電圧最大比 3.66e-3、事象数 7,303 → 7,309）となり、`benchmarks/work_counts.json` の同モデルのみ更新した（20 µs 版はバイト一致）。設計判断は ADR 0009。
* **core:** 分割回路で部分ごとに開閉を解くとき、すべての制御ブロックが部分ごとに独立して評価できる回路（単一部分の計測・素子信号のみを参照する状態ありブロック `pi`・`pll`・`integrator`・`positive_sequence`・`delay`・`timer`・`initial_value`・`lag`・`lead_lag` 等と、複数部分から共有される無状態ソース `constant`・`sine_wave`・`triangle_wave`・`step`・`ramp` 等）を部分単位の独立サブグラフ（`PartControls`）へ分割して評価できるようにした。格子点では正規の `evaluate`（状態更新・`step_on_grid` 判定・ループ収束を含む）を実行し、刻み内では自部分の `PartPreview` と搬送波頂点を使う。静かな刻み（`plain_step`）と動作刻み（`step_parts`）の双方で一貫して評価し、刻み末に出力値とループ反復回数・エラー優先順を全体 `Controls` へ同期する（部分跨ぎ計測・線路電流計測・外部コントローラフック・刻み内状態更新ブロック・DLL ブロックを含む場合は自動で全体 `Controls` 評価へフォールバックする）。全例題・ベンチマークモデル（53/53 件）の出力・`events.csv` および `benchmarks/work_counts.json` は変更前とバイトまで同じ。
* **core:** 分割回路で部分ごとに開閉を解くとき、複数スレッドかつすべての線路の伝搬時間が十分長く両端が `LOCK_ACTIONS` を越えて固定され、制御がないか `PartControls` に独立分割できている回路（外部コントローラフックなし）では、1 回のスレッドプール受け渡しの中で各部分が伝搬遅れの範囲の最大 L 刻み（2S-DIRK のセル再配置では `min(floor(τ/h) - 1, 16)`、台形則では `min(floor(τ/h) - 2, 16)`、L ≥ 2 で有効）をまとめて並列に解く窓チャンク実行を導入した。`BergeronLine` に `min_travel_steps`・`max_chunk_steps`・`extend_keep`・`both_ends_locked` とステップ比較による公開スロット選択を足し、チャンク内の刻み別 `solves` 最大値集約・`PartBalance` 窓境界の整合・出力行（間引き含む）と信号プローブ・`grid_forming_limits`・台形則の交互振動監視（W225）・決定論的エラー順序（刻み・段階・部品／制御評価順）をすべて単一スレッド（L = 1）と一致させた。さらに `threads: "auto"` の探索期間も L 刻みチャンク単位で計測するようにし、頻繁に開閉する `grid` 系統を含めて並列実行を確実に選択できるようにした。既存全 53 モデル（例題 50・ベンチマーク 3）の出力・`events.csv`・`benchmarks/work_counts.json` は変更前とバイトまで同じで、1/2/4/8 スレッド・`auto` 間で完全ビット一致を保つ（実測は `docs/performance.md`）。

### Tests

* **model:** `proptest`（`1.11.x`、`default-features = false`・`std`・`handle-panics`、MSRV 1.85 対応）をワークスペースの `[dev-dependencies]` に導入して `THIRD-PARTY-LICENSES` を更新し（リリースバイナリおよび WASM の依存は不変）、`openkeito-model` の構造的プロパティテスト（`proptest_roundtrip.rs`、5 プロパティ）を追加した。対応する全モデル形式バージョン（`"0.1"`〜`"0.23"`）の妥当モデル・制御・スイッチ・周波数スキャン・`VersionRule` 境界について、JSON ラウンドトリップ（浮動小数相対誤差 1e-12 以内・警告コード一致）・`normalize` 冪等性・`parse_str`/`topology` 整合・`migrate` 意味保存と固定点・`FormatVersion` の `Display`/`parse` ラウンドトリップを検証する（既定 64 ケース、`PROPTEST_CASES` で変更可、`proptest-regressions/` は生成しない）。
* **core:** `openkeito-core` に `proptest` による 3 つの物理性質・表現不変性テスト群（11 プロパティ、ワークスペース計 16 プロパティ）を追加した（既定 64 ケース、`PROPTEST_CASES`／`PROPTEST_RNG_SEED` で変更可、`proptest-regressions/` は生成しない）。(1) 受動性・非発散（`proptest_passivity.rs`、5 プロパティ）：2S-DIRK・台形則の両法で、ランダム受動 RLC 回路・結合 RL＋2 巻線変圧器・無損失 LC 回路・受動スイッチ投入（`grid`／`interpolated`）・3 巻線変圧器の全出力有限性と毎刻みの蓄積エネルギー非増加（不整合初期条件での `t = 0+` 落差を `E_spec` で基準化）。(2) 線形性（`proptest_linearity.rs`、2 プロパティ）：RLC＋電圧源／電流源＋任意 `vcvs` の斉次性（`none`／`steady_state`）および RLC＋2 巻線変圧器＋2 電源（Sine／Step・Ramp）の重ね合わせ（電流列の許容床に理論式由来の `t = 0+` 丸め項 `100 * (C_max * V_max / (1e-6 * h)) * eps` を適用）。(3) 表現・ソルバ不変性（`proptest_invariance.rs`、4 プロパティ）：非 `gnd` ノード・部品の全単射リネームでのビット一致、並列 R/L/C 枝を含む部品順列・端子極性反転での解の保存、4〜20 段 RLC ラダー（`AUTO_SPARSE_UNKNOWNS` 跨ぎ）での `dense`/`sparse` 一致、`bergeron_line` 分割 3 相回路の `threads`・`part_order` に対するビット一致。

### Documentation

* **docs:** 設計判断 ADR 0009「分割回路の各部分はダイオード閾値のピークと定期刻みの条件数を自部分だけで持つ」を足し、`docs/adr/README.md` と `docs/numerical-method.md` の分割実行・ダイオード閾値・最小分割幅の記述を合わせた。
* **docs:** 2S-DIRK の線路セル再配置（ADR 0007）について、段の内積 M = P / ΣP = 2γ P（γ = 1 − 1/√2）に対する散逸行列 G = Aᵀ M + M A − b bᵀ = ((17 − 12√2)/2)[[1, −1], [−1, 1]] = 2γ⁴[[1, −1], [−1, 1]] ⪰ 0 から、刻み長に依らない散逸不等式・周波数領域反射ノルム ≤ 1・段数間写像（1 段→2 段の等長、2 段→1 段の唯一な縮小 bᵀ）・重なり重みによる大域エネルギー収支（無損失・有損失の `bergeron_line` と極なし受動 `frequency_dependent_line`、分割実行を含む、セル内で線形受動な終端とスイッチ）の代数証明を `docs/adr/0007-line-reads-delayed-waves-by-cell-remap-after-lock.md` と `docs/numerical-method.md` に追記し、`docs/capabilities.md` と `lines.rs` の注釈をそろえた。証明の対象外（非線形終端・固定前・極のある `frequency_dependent_line`・`phase_domain_line`・台形則）を明記した。コードの動作と結果は変わらない。

## 0.37.1 (2026-12-19)

モデル形式は `"0.23"` のまま。`examples/` 50 件と `benchmarks/models/` 3 件の出力・`benchmarks/work_counts.json` は前の版と変わらない。

### Features

* **model:** 新しい診断 **W273**（検証時）。`switching: "interpolated"` で、格子点から数える（`count_from` が `"grid"`、既定）`timer` の入力が刻みの中で変わり（搬送波・`sine_wave`・`ramp`・`time_series`・格子点の間の `step`・`pll` の角から、刻みの中で入力に従うブロックを通って届く）、`delay_s` が 10 刻みより短いとき、遅れが最大 1 刻み長くなることを知らせる（ヒントは `"count_from": "instant"`）。測定量や動的ブロックからの入力、`"instant"`、10 刻み以上の遅れには出ない。`switching: "grid"` で `two_level_bridge` の `dead_time_s` が刻みの整数倍でなく 10 刻みより短いとき（整数の刻みに切り上げられる）にも出す。例とベンチマークの 53 モデルでは 0 件。

### Bug Fixes

* **core:** `count_from: "instant"` の `timer` が、素子の開閉を伴わない入力の変化でも刻みの中の瞬時から遅れを数えるようにした（`switching: "interpolated"`）。これまでは、その瞬時に解がゲートの信号で素子を開閉したときだけ瞬時を取り込み、そうでなければ次の格子点から数えていたので、遅れが最大 1 刻み長くなっていた。部分の終わりを探すときに、`"instant"` のタイマーの入力が変わった瞬時をゲートと同じ先読みの二分法（40 回）で探し、タイマーだけがその瞬時を取り込む（刻みは分けない）。素子の開閉と同時の変化は今までどおり開閉のときに取り込む。部分がダイオードなどのゼロ交差で短くなったときは、交差より後に取り込んだ瞬時を戻し、交差から探し直す（戻さないと、交差のあとに入力が立ち上がった off-delay が、立ち上がりより前から 1 を保つ）。h = 5 µs・遅れ 2 µs で、デッドタイムより短いパルス（変調率 0.995、`two_level_bridge` 自身も当たる）・利用者が自分でずらした下アームのゲート・タイマーの連鎖・スイッチを単独で保持する off-delay の 4 つの型の誤差が、最大 4.7〜5.0 µs から 1e-17 s 程度になった（試験は 1e-12 s 以内）。**結果が変わるのは、`"instant"` のタイマーの入力が素子の開閉と同時でない瞬時に変わるモデルだけ**で、`examples/` 50 件と `benchmarks/models/` 3 件の `result`・`events` は前の版とバイトまで同じ、`benchmarks/work_counts.json` も変わらない。`two_level_bridge` と手で書いた 12 素子は、短いパルスを含む場合もバイトまで同じ。形式の版は変えず、`count_from` の既定は `"grid"` のまま。刻みの中の瞬時は格子点や前の瞬時から `min_part`（刻みの 1e-6、行列の条件が悪いと最大 5 %）以内なら寄せられるので、遅れはその範囲で `delay_s` からずれうる。設計判断は ADR 0008。
* **model:** `command` で開閉する `switch`・`three_phase_switch` にも、開閉のあとのループ（W142）と浮いた節点（W143）の警告が出るようにした。今までは時刻（`close_time_s`・`open_time_s`）で動くスイッチにだけ出て、指令で開閉する遮断器は `validate` で見つからず、実行の途中で E200 になっていた。`command` のあるスイッチは `initially_closed` と反対の状態（`three_phase_switch` は相ごと、と 3 相まとめて）を、t = 0 と時刻で動くスイッチ・事故の各動作のあとの状態のそれぞれを土台に調べ、「if the command of "CB" (switch) opens it」のように言う（信号は実行でしか分からないので、その状態にならないこともある）。それぞれの状態にすでにある輪・浮いた節点は重ねて言わない。`examples/` 50 件と `benchmarks/models/` 3 件に新しい警告は出ず、出力・`benchmarks/work_counts.json` は変わらない。

### Tests

* **cli:** 保護のトリップと遮断器の遅れを 1 回の実行で書いたモデルが、2 回回し（1 回目でトリップの時刻を取り、2 回目で `open_time_s` をその時刻＋遅れにする）と一致することを固定した（`breaker.rs`）。遅れが刻みの整数倍なら `result.csv`・`events.csv` がバイトまで一致（`grid`・`interpolated`）、刻みの中で終わる遅れでも事象の時刻は 1e-12 s、列は相対 1e-12 以内で、各相は指令のあとの自分の最初の電流零点で開く。指令はレベルで、零点を待つ間に 0.5 以上へ戻ると開極をやめること、`flip_flop` で保持すれば零点で開くことも固定した。

### Documentation

* **docs:** 設計判断 ADR 0008「瞬時から数えるタイマーは、入力が変わった瞬時を先読みで見つけて取り込む」を足した。`docs/model.md` の `timer` と「Two-level bridge」（`min_part` の範囲で `dead_time_s` に一致し、1e-12 s は例での値で保証ではないこと）、診断の表（W273）、`docs/numerical-method.md` を書き直した。
* **docs:** `docs/model.md` の「Breakers」に、指令がレベルであること（零点を待つ間に戻ると開極を取り消す）、トリップ優先の組み方（`flip_flop` の `dominant: "set"`）、保護のトリップ 1 回回しと 2 回回しの一致、W142／W143 が `command` の状態も見ることを書き、診断の表を直した。`docs/capabilities.md` の遮断器の行に 1 回回しの一致を足した。

## 0.37.0 (2026-12-19)

モデル形式を `"0.23"` に上げる（制御ブロック `positive_sequence`、`pll` の `hold_angle_inputs`・`hold_angle_minimum_pu`、`grid_following_converter` の `pll_hold_angle`）。形式 `"0.22"` までのモデルは読み書きとも今までと同じ。

### Features

* **model/core:** モデル形式を `"0.23"` に上げ、制御ブロック `positive_sequence` を足した（`pll` の保持中の角を正相に合わせる機能の土台）。3 相の信号 `inputs`（[a, b, c]）と `nominal_frequency_hz`（f0、> 0、定格周波数で、測った周波数ではない）から、遅れ信号の打ち消し（DSC）で正相を取り出す。αβ のベクトル s = α + jβ = ⅔(a + e^{j2π/3} b + e^{j4π/3} c) に対し y(t) = (s(t) + j s(t − T/4))/2、T = 1/f0（p_α = (α − β_d)/2、p_β = (β + α_d)/2）。出力は `<名前>.a`・`.b`・`.c`（正相の相量）、`.magnitude`（その波高）、`.angle`（rad、[−π, π]、大きさ 0 のとき 0.0、NaN は出さない）で、`pll` が同期したときの角と同じ。T/4 の遅れは `delay` と同じ履歴と直線補間（刻みについて 2 次精度）で、T/4 が刻みの整数倍なら 1e-9 以内（50 Hz・10 µs など）、そうでなければ補間の分（60 Hz・50 µs で、逆相 0.5 pu があれば 2.8e-5 pu、正相 1 pu だけなら 2.0e-5 pu）。**t = 0 より前の履歴は t = 0 のベクトルを f0 で戻した値**（s(−mh) = s(0) e^{−j2π f0 m h}）で埋めるので、平衡の定常から始めるモデルは最初の格子点から 2e-5 pu 以内で、W220 も出ない（定数の履歴の `delay` では最初の T/4 で最大 45°・0.29 pu 外れる）。事故の始まり・除去のような階段では、最初の T/4 は (s_new + s_old)/2、そのあとは s_new（解析式と 1e-12）。f0 からのずれ f では角が (π/4)(1 − f/f0)（60 Hz の 59 Hz で +0.75°）、大きさが cos((π/4)(1 − f/f0)) 倍、逆相が sin((π/4)|1 − f/f0|)（1.31 %）漏れ、5・7 次（と 17・19 次）は 0、11・13 次は 1 で通る（式と 1e-3 の相対、高調波は 1e-9）。出力は同じ格子点の入力に依る（直達あり）ので、状態を持つブロックを通らない閉ループは E171。ブロックは出力を 5 つ持つので、制御の評価の 1 ブロックあたりの出力の上限（`MAX_OUTPUTS`）を 4 から 5 にした（既存のブロックの結果は変わらない）。**`positive_sequence` を書かないモデルは、展開・要素・結果・`summary.json` の `solver`・`benchmarks/work_counts.json` がビットまで同じ**（`examples/` 49 件と `benchmarks/models/` 3 件の出力が前の版とバイト一致）。設計判断は ADR 0006。
* **model:** 新しい診断 **W241**（`positive_sequence` の T/4 が刻みの 10 倍より短い、つまり刻みが 1/(40 f0) より粗い。補間の誤差が刻みの 2 乗で増える）。`nominal_frequency_hz` が 0 以下・有限でない、または T/4 が刻みの 1e8 倍を超えるときは E130、形式 `"0.22"` 以前の宣言で使うと E102。
* **web:** 制御ブロック `positive_sequence` の記号を足した。
* **model/core:** `pll` に任意の `hold_angle_inputs`（3 つの信号 [a, b, c]、`hold` が要る。なければ E291）と `hold_angle_minimum_pu`（既定 0.02、`rated_amplitude` に対する比、0 以上 1 未満で、`hold_angle_inputs` が要る。範囲外は E130、`hold_angle_inputs` なしは E291）を足した（形式 `"0.23"`、前の版では E102）。保持中（`hold` が 0.5 以上）、入力の正相ベクトルの大きさがガード以上なら θ はその角 atan2(β₊, α₊) になり、未満（大きさ 0 を含む。atan2(0, 0) は取らない）なら今までどおり θ に保持した周波数の分を足す。保持する周波数と `frequency_hz` の出力は今までどおり ω0 + I（角の進む速さではない）。保持が終わると、その θ と保持した積分から跳びなしに続ける。`hold_angle_inputs` を書かない `pll` の計算は今までと同じで、`examples/` 49 件と `benchmarks/models/` 3 件の出力は前の版とバイトまで同じ、`benchmarks/work_counts.json` の既存の項目も変わらない。
* **model/core:** `grid_following_converter` に任意の `pll_hold_angle`（`"advance"`、既定で今までの保持。`"positive_sequence"` は端子電圧から `<名前>.pos`（`positive_sequence`、定格周波数）を作り、`pll` の `hold_angle_inputs` に `<名前>.pos.a`・`.b`・`.c` を、`hold_angle_minimum_pu` に 0.02 を渡す）を足した（形式 `"0.23"`）。`pll_freeze_voltage_pu` がなければ E291。事故の始まりの位相の跳びが保持中の座標の誤りとして残らない。水電解の事例（30 Ω の 3 相地絡、事故前 3050 V）で直流電圧の最小は、保持なし 1743 V・今までの保持 1113 V に対して 2095 V、保持中の座標の誤りは 0.4°（今までの保持は 60°）、除去後の周波数の振れは 19.0 Hz（保持なし）に対して 0.7 Hz。事故の始まりと除去の直後の T/4 は `positive_sequence` の出力が新旧の平均になり、座標が一時ずれる。書かない・`"advance"` のときは展開も結果も変わらない。
* **model:** 新しい例題 `examples/frt_positive_sequence.json`（`examples/frt.json` に `pll_hold_angle: "positive_sequence"` を足したもの。`frt.json` は変えない）。最初の事故（0.47 pu、位相の跳び約 60°）で、`frt.json` は無効電力 0.16 pu・有効電力 0.37 pu、こちらは無効電力 0.40 pu・有効電力 0。
* **web:** 例題 `frt_positive_sequence.json` を足した（50 件）。

### Bug Fixes

* **core:** 端がよく開閉する線路が 0.24.1 と同じように発散するのを直した。線路の両端の区域の動作が合わせて 8 回を超えたあと（固定のあと）の遅れた波の読み方を、2S-DIRK の `bergeron_line` と極の無い（Yc・P が定数の）`frequency_dependent_line` では**解いたセルの重ね合わせ（remap）**に替えた。セルは方法の 1 刻み（規則的な刻み、分割刻みの部分、後退 Euler の半刻み）で、段は 1 遅れ時間前に重なるセルを重なりの長さで重みづけ、同じ順の段の値を読む（2 段のセルを 1 段のセルが読むときは方法の重み b = (1 − γ, γ)）。重みは負でなく、段に依らず、行和 1、長さで重みづけた列和がセルの長さ以下で、2S-DIRK の段の内積 P と散逸不等式（数で確かめた事実、代数の証明は未）から、受動な終端の間の無損失の線路は動作がどう並んでも増えない。台形則では固定のあと、刻みの整数倍でない遅れを同じ場所の 2 刻みの直線で読む。極のある `frequency_dependent_line`、`phase_domain_line`、台形則の整数倍の遅れ、固定の前の読み方は変えていない（ビットまで同じ）。線路と開閉の回路 19,820 通りで、比 3 を超えるものが 53 → 15（4 倍の長さで増え続けるものは 39 → 1、残る 1 は 0.24.1 でも発散する極のある当てはめた線路）、台形則 1,080 通りで 10 → 0、ほとんど電流の流れないスイッチの 2,700 通りで 25 → 0、0.24.1 で有界なものを新しく発散させたものは 0。0.24.2 から発散していた無損失の `frequency_dependent_line` の 2 回路も有界になった。**精度の代償**: 規則的な刻みでは同じ場所の 2 刻みの直線、長さの違うセルでは 1 次なので、よく開閉する `bergeron_line` の精度が下がる（3 導体の線路の PWM の負荷、h/20 の解との rms 誤差が 5〜100 刻みごとの開閉で 9.03〜5.22 % → 17.40〜6.92 %、+33〜+93 %）。`examples/` は `pwm_inverters_8_divided` 以外ビット一致で、`benchmarks/work_counts.json` は `pwm_inverters_8_divided` の 4 つの数（事象 7,307 → 7,303、分解 10,293 → 10,286、再解 4,935 → 4,931、解 10,520 → 10,519）が変わる。部分ごとに動作を取る分割の計算は分けない計算から離れる（`partition.rs` のダイオードの回路で 0.97 % → 7.1 %（grid）、1.2 % → 8.8 %（interpolated））。設計判断は ADR 0007。

### Documentation

* **docs:** 設計判断 ADR 0007「多くの動作のあと、線路は解いたセルの重ね合わせで遅れた波を読む」を足した。`docs/numerical-method.md` の「Actions」「Scans」「Limit」と `docs/capabilities.md` を書き直した。
* **docs:** 公開する文書とテストのコメントから、公開しない開発メモへの言及と、公開の履歴で辿れないコミットの参照を除いた（`CHANGELOG.md` の過去の版の項目、`paper/README.md` の出典の書き方）。公開しない開発メモだけを書いた項目 1 行を除き、公開項目の内容と数値は変えていない。
* **docs:** 設計判断 ADR 0006「保持中の PLL は正相の角に従い、正相の取り出しは制御ブロックにする」を足した。`docs/model.md` に「Positive sequence」の節と W241、形式 `"0.23"` を足した。

## 0.36.0 (2026-12-18)

モデル形式を `"0.22"` に上げる（電解槽 `electrolyzer_stack` の温度の信号と PEM セルの `tafel`、3〜8 巻線の単相 `transformer` とその `short_circuit`・`magnetizing_leakage`）。2 巻線の `transformer` は読み書き・回路・結果とも今までどおりで、例 47 件と `examples/grid_test` の CSV は変更前とバイトまで同じ、`benchmarks/work_counts.json` の既存の値も変わらない（新しい例 1 件の分を足した）。

### Features

* **model/core:** モデル形式を `"0.22"` に上げ、電解槽 `electrolyzer_stack` の温度を制御の信号にできるようにした。任意の `temperature_signal`（°C）と、それを書くときは必須の `minimum_temperature_c`・`maximum_temperature_c`（書かない `temperature_signal` に付けると E132）、任意の `reversible_voltage_slope_v_per_c`（既定 0、基準は `temperature_c`: u_rev(T) = u_rev + k (T − temperature_c)）を足した。信号は格子点で読み、範囲に寄せて次の 1 刻みのあいだ保つ（外れた格子点は W272 が数える。NaN・Inf は E251）。抵抗 N r(T)/A・可逆電圧 N u_rev(T)・活性化 (N s(T), t(T)/A) が信号に追随し、`temperature_c` は制御を評価する前（t = 0 の前、直流・phasor の初期化）の温度になる。抵抗の変化は `controlled_resistor` と同じ切替（イベントなし、行列の因数分解し直し、台形則では後退オイラーの半刻み 2 つ）、可逆電圧と活性化は右辺だけの変化で、解析ヤコビアンと Newton 反復は変えていない。`temperature_signal` があるときだけ信号 `<名前>.initial_temperature_c`（定数 `temperature_c`）が増え、温度を積分する `integrator` の `initial_value` に渡して t = 0 の跳びを防げる。範囲全体で r > 0・s ≥ 0・t ≥ 0（端と頂点）、min < max、`temperature_c` が範囲内、t2・t3 が 0 でなければ範囲が 0 °C を含まないことを E130・E132 で確かめる（カタログの係数は 106.7 °C を超えると t < 0 になるので、最大 110 °C は E130）。熱の収支は部品に入れず制御ブロックで組む（ADR 0003）。**`temperature_signal` を書かないモデルは、展開も要素も通る道が前と同じで、結果・`summary.json` の `solver`・`benchmarks/work_counts.json` はビットまで同じ**。信号が `temperature_c` に等しい実行は、信号のない実行と `result.csv`・`events.csv`・警告・`solver` がバイトまで同じ（`crates/openkeito-cli/tests/electrolyzer_temperature.rs`）。温度の段（40 → 80 °C）で、定電圧源での電流が各温度の式の数値解と 1.9e-12（相対、2 組の係数、2S-DIRK と台形則）。`ElectrolyzerStack::at(T)` は `T = temperature_c` で既存の `resistance_ohm()`・`activation()`・`stack_reversible_voltage_v()` とビットまで同じ。
* **model/core/py:** 電解槽 `electrolyzer_stack`（形式 `"0.22"`）に、PEM セルを物理の Tafel の形で書く任意のブロック `tafel` を足した。`electrons`（整数、≥ 1）、`anode`・`cathode`（各 `exchange_current_density_a_per_m2`（> 0）・`charge_transfer_coefficient`（> 0）・任意の `activation_energy_j_per_mol`（≥ 0、既定 0））、`membrane_area_resistance_ohm_m2`（≥ 0）・任意の `membrane_arrhenius_k`（既定 0）・任意の `other_area_resistance_ohm_m2`（≥ 0、既定 0。膜とこれの和は > 0）で、値は `temperature_c` のときのもの。温度は絶対温度 T_K = T + 273.15 で扱うので、0 °C を含む範囲（−10〜95 °C など）も使える（Ulleberg の形は t2/T のため 0 °C を使えない）。係数は `ElectrolyzerStack::at(T)` が (E, R, a, b) として与える: a = N ln10 (R_g T_K/(nF)) (1/α_a + 1/α_c)、b = 1/(i0,eff(T) A)（ln i0,eff は 1/α で重みを付けた平均、i0(T) = i0(T0) exp(−E_a/R_g (1/T_K − 1/T0_K))）、R = N (r_m(T) + r_o)/A（r_m(T) = r_m(T0) exp(B (1/T_K − 1/T0_K))）、E = N u_rev(T)。「+1」は残し（`a log10(b|I| + 1)`）、`Activation` 要素・ソルバーは変えていない。`tafel` は Ulleberg の 3 係数（`ohmic_coefficients`・`overvoltage_coefficients`・`current_density_coefficients`）とどちらか一方で、3 係数を任意の欄にし、両方ある・両方ない・一部だけ欠けているときは E291、`tafel` の値の誤り（`electrons` 0、i0・α が 0 以下、負の抵抗など）と温度範囲の端で係数が有限の正にならないときは E130、形式 `"0.21"` 以前に `tafel` を書くと E102。**Ulleberg の形のモデルは、結果・`summary.json` の `solver`・`benchmarks/work_counts.json` ともビットまで同じ**。Pfennig ら（2025）のセル（板と集電体を 1 枚ずつ）で、60 °C・2.4374 A/cm² の式は 1.91342 V（部品は「+1」の 0.04 mV を足して 1.91346 V、論文の表は 1.91830 V）、20〜90 °C で部品は式に s·log10(1 + i0,eff/j) を足したものと 1e-12 以内、図 8 から読んだ 3 A/cm² の 0・30・60・90 °C の値との差は +2.5・−7.3・−6.3・−7.9 mV（読みは約 ±10 mV）、定電圧源での電流は −10〜90 °C の式の数値解と 9.2e-12（相対）、20 → 80 °C の温度の段で 7.2e-13、信号が `temperature_c` に等しい run は信号のない run とバイトまで同じ。Ulleberg の形を温度の範囲に当て直すと膜の Arrhenius 型の抵抗が直線にならず、40〜80 °C で最大 9.7 mV、20〜90 °C で 37 mV ずれる（ADR 0005）。Python の `openkeito.electrolyzer`（`stack_voltage`・`stack_current`・`stack_power`・`power_to_voltage_table`・`stack_at_power`・`size_stack`）は `tafel` の形も評価し、任意の `temperature_c=` で温度を上書きして評価できる（Ulleberg の形も、`reversible_voltage_slope_v_per_c` を含めて）。`tafel_coefficients` は 1 つの温度用の関数として残した。
* **model, core:** 単相の `transformer` を 2〜8 巻線にした（形式 `"0.22"`）。`windings` と `rated_voltage_kv` を巻線の数だけ書き、3 巻線以上は対ごとの短絡インピーダンス `short_circuit`（`windings: [i, j]`、`impedance_percent`、`resistance_percent`、対の基準容量 `base_power_mva`、既定は `rated_power_mva`）で書く。漏れは巻線 0 に換算した (N−1)×(N−1) の縮約行列（Dommel、抵抗とリアクタンスを別々に）で、巻線 k ≥ 1 ごとの理想変圧器と N−1 導体の結合 RL、巻線 0 の端子の励磁で組む（新しい要素はない）。検証とソルバは同じ関数 `Transformer::leakage_matrices` の行列を使う。星形等価の枝が負の組（x 2・8・3 % → 3.5・−1.5・4.5 %）も通り、対ごとの短絡試験は 3・4・8 巻線で 2.9e-15 以内でその対の値を返す。負荷・開放の巻線・励磁の前の漏れのある定常は閉じた式と 1e-12 以内、負の星形の波形は 2S-DIRK・台形則とも (ωh)² で定常に近づく（20 µs で 1.2e-6・2.3e-7）。電流の列は `I(<name>.0)` … `I(<name>.<N−1>)`。任意の `magnetizing_leakage`（巻線 0 の端子から励磁までの漏れ）で励磁の位置を動かせ、対 (0, 1) の漏れの半分を置いて他の巻線を開くと、その対の 2 巻線の T 形と突入電流が波高の 1e-9 以内で一致する。飽和・タップ（巻線ごとの定格電圧、事象は変圧器に 1 回）も 2 巻線と同じに扱う。2 巻線は今までの T 形の経路をそのまま通る。決定は docs/adr/0004。
* **model:** 新しい診断: **E340**（巻線の数が 2〜8 でない、`rated_voltage_kv`・`tap_changes[].rated_voltage_kv` の長さが巻線の数と違う。`three_phase_transformer` のタップの長さが 2 でないときも）、**E341**（2 巻線の `short_circuit`・`magnetizing_leakage`・`impedance_percent` なし、3 巻線以上の `impedance_percent`・`resistance_percent`・タップのインピーダンスの上書き、対の欠け・重複・範囲外・i ≥ j）、**E342**（縮約したリアクタンス行列が正定値でない、つまり受動の変圧器の値でない。3 巻線では対のリアクタンスの平方根が厳密な三角不等式を満たさない。`magnetizing_leakage` のリアクタンスが他の巻線をすべて短絡した巻線 0 のリアクタンス以上のときも）、**W340**（縮約した抵抗行列が半正定値でない。全巻線を短絡したときの増大の時定数を示し、実行は止めない）。2 巻線で `impedance_percent` を書かないモデルは、今までの E001 に代わって E341 になる。
* **web:** `transformer` の記号を N 巻線にした（巻線 0 を左、巻線 1〜N−1 を右に 2 トラックずつ）。2 巻線の記号は今までと同じ。新しい例 `examples/three_winding_transformer.json`（星形等価に負の枝のある 3 巻線、1 巻線の事故）。
* **model/web:** 例題 `examples/electrolyzer_thermal.json`（形式 `"0.22"`）を足した。PEM スタック（25 セル、0.6 m²、Pfennig らのセルを `tafel` で）に一定の 14 624 A（2.4374 A/cm²）を流し、温度を制御の信号（`temperature_signal`）にして、発熱（`EL1.p` − N·U_tn·`EL1.i`、始めは 158.0 kW）・損失 67 W/K・PI の冷却（0〜250 kW、設定 75 °C）・熱容量 20 kJ/K（論文のスタックの 815 kJ/K の約 1/40）の熱収支を制御ブロック（`gain`・`sum`・`expression`・`pi`・`integrator`）で組み、`EL1.initial_temperature_c` から始めた温度を `sampler`（20 ms）でスタックに渡す。8 s で温度は 60 °C から 76.54 °C（2.78 s）を経て 75.41 °C、セル電圧は 1.9135 V から 1.8778 V（−2.31 mV/K）。警告は W183 だけ（W220・W272 なし）。因数分解は 160 000 刻みで 611 回（温度を毎刻み読ませると 160 007 回）。`web/examples.json` に載せ、`benchmarks/work_counts.json` に項目 `electrolyzer_thermal` を足した（既存の項目の数は変えていない）。
* **py:** `from_opendss` の 3〜8 巻線の変圧器を、相ごとに単相 N 巻線の `transformer` 1 台（形式 `"0.22"`）で写すようにした。対 (i, j) ごとの `short_circuit` は、%X を `XscArray`（12, 13, …, 1N, 23, …）から、%R を巻線 i と j の %R の和から取り、すべて巻線 1 の kVA が基準（`base_power_mva` は書かない）。3 巻線の内部の星形の節点 `<名前>_star<k>` と単相 2 巻線 3 台はなくなり、星形等価の枝が負の組（XHL 2・XHT 8・XLT 3 % で L が −1.5 %）も通る。巻線 1 に換算したリアクタンス行列が正定値でない（受動の変圧器の値でない）組と 9 巻線以上は、要素名を付けた `ConversionError` で拒む。Δ 巻線の向き、Y 巻線の中性点、タップの扱いは 2・3 巻線と同じで、励磁と浮き防止は今までどおりエンジンの Yprim の差を測って変圧器の外に置く。2 巻線だけの回路は形式 `"0.14"` のままで、出力も今までと同じ。3・4 巻線の部品はエンジンの Yprim と列ごとに最大の要素の 1.3e-15 以内で一致し（負の星形、センタタップ、巻線ごとに kVA の違うもの、励磁とタップ）、Δ の向きは 4 巻線の結線・電圧の順・ANSI/Euro の総当たり 720 回路でもエンジンと一致する（潮流と 3.4e-10 pu）。IEEE 8500 節点の単相 3 線の変圧器 1,177 台はそれぞれ 1 台になり、部品は 16,680 から 14,326、節点は 9,708 から 8,531 に減って、潮流との差は 3.6e-10 pu のまま。PowSyBl の 3 巻線は、IIDM が脚ごとの g・b と複素比のタップを持つため、3 脚の星形のまま残す。

### Bug Fixes

* **py:** `from_opendss` が 3 巻線の変圧器のリアクタンスを `Transformers.Xhl`・`Xht`・`Xlt` から読んでいたため、`XscArray` で与えた（あとから XHL などを書かない）変圧器では、エンジンが使う値ではなく既定の 7・35・30 % を使い、潮流と 4.4e-2 pu ずれていた。エンジンが持つ `XscArray` を読むようにした（上の N 巻線の変換と同じ変更）。

* **py:** pandapower の `trafo3w` を変換できるようにした（`UNSUPPORTED_TABLES` から外した）。1 行を、相ごとに単相 3 巻線の `transformer`（`trafo3w<k>_a`・`_b`・`_c`、形式 `"0.22"`）3 台に写す。対ごとの `short_circuit` は表の `vk_*_percent`・`vkr_*_percent`（基準は対の `sn` の小さいほう / 3）、定格電圧は結線が Y なら `vn/√3`、Δ なら `vn`、損失側（`trafo3w_losses` か行の `loss_side`）を巻線 0 にして励磁を `magnetizing_leakage`（その星形の枝の半分、`"star"` は 1 本分）の後ろに置く。時計は 30° 刻みで、`vector_group` の文字（`"YNyn0d5"`・`"YN0yn0yn0"`）か、なければ偶数の時計は接地 Y・奇数は Δ とし、非接地 Y の中性点は節点 `trafo3w<k>_<side>_n`。タップは `tap_side` の hv・mv・lv（Ratio・Symmetrical・Ideal）で巻線の定格電圧を替え、`tap_at_star_point` ではその枝の漏れも pandapower の等価 2 巻線変圧器と同じに替える。開いたスイッチ（`et == "t3"`）と在籍外の母線は端を独立した節点にし、`branch_powers` は `trafo3w<k>` に 3 側の電力を返す。星形の枝が負でも対のリアクタンスが受動なら通し、受動でない組と、励磁を置けない組は要素名つきの `ConversionError` にする。抵抗が半正定値でない組（`example_multivoltage`）はそのまま書き、W340 で知らせる。`example_multivoltage`（`impedance`・`xward` を止めたもの）の全母線電圧と 3 側の電力は潮流と 1e-8 pu 以内、合成の網（時計、タップ、損失側 4 通り、星形の負の枝、開いた端）も同じ範囲で一致する。`vk0_*`・`vkr0_*`、`tap_dependency_table`、`impedance`・`xward` は引き続き未対応。

### Documentation

* **docs:** 設計判断 ADR 0003「電解槽の温度は制御の信号で、熱のモデルは部品の外に置く」と ADR 0005「PEM セルは物理の Tafel の形で電解槽に与える」を足した。
* **docs:** 設計判断 ADR 0004「単相 N 巻線の変圧器の漏れを、巻線 0 に換算した 1 つの縮約行列で書く」を足した。
* **docs:** 手引き `docs/tutorial/03-electrolyzer-thermal.md`（と図を作る `03_electrolyzer_thermal.py`）を足した。温度を制御の信号にした PEM スタックの熱収支を制御ブロックで組み、式（`electrolyzer.stack_voltage(..., temperature_c=T)`）との比べ（サンプルの間は 2.8e-10 V）、`sampler` で因数分解を抑える効き（611 回・8 017 回・160 007 回）、温度の上限と W272 を示す。手引き 02・`docs/model.md`・`docs/capabilities.md`・`docs/python.md`・`README.md` から結ぶ。

## 0.35.0 (2026-12-18)

モデル形式は `"0.21"` のまま。`benchmarks/work_counts.json` は変えていない（台形則で半刻みを取った run と W222 で `t = 0+` の区間を広げた run の `summary.json` の `solver` の数は変わり得る）。

### Features

* **core:** 台形則の実行の終わりに、C の電流 C dv/dt と L の電圧 L di/dt（線形の C・L のすべて。出力列に出さないものも含み、非線形の L と回転機は見ない）の刻みごとの交番が増え続けていれば、新しい警告 **W225** を 1 run に 1 件（交番が最も大きい部品）出すようにした。警告だけで、値と実行の状態は変えない（2S-DIRK の実行は見張らない）。台形則の安定関数は無限遠で −1 なので、回路が代数的に決める量が交番を持ち続け、その量の微分を別の量がさらに取る回路（C の電圧が代数的に決まり、その電圧が別の代数的な微分、たとえば電流源の cutset にある L の電圧を含む DAE index 3）では、C の電流の交番が刻みごとに 4Ca/h ずつ増える。刻みを小さくしても刻みあたりの増加は変わらず（50 µs と 5 µs でどちらも 1.4 A/刻み、20 ms で 525 A と 5350 A。2S-DIRK は 4.7e-4 A と 4.7e-6 A）、動作・始まり・半刻みのどれもが種になる。判定は、4 階差分/16 の最大を run を 20 等分した区間ごとに取り、最後の区間が値のなめらかな部分の最大の 1 % 以上（下限は同じ種類と未知数の最大の 1e-3）、中ほどの区間の 1.3 倍以上、そこから後の区間の 1/10 以上で、ほぼ減らずに続く値を拾う。区間あたり約 1.33 倍を超えて増える値（不安定な回路や方法の増加で、2 倍の増加は W223 が拾い、その間は何も言わない）と、80 刻み未満の run、一度きりの動作の跳びは拾わない。例題 47 個とベンチマーク 3 個を台形則で 200・2,000・5,000・20,000 刻み回して 0 件、index 3 の乱数回路 592 個では 200 刻みで 390 個に出て、2S-DIRK より 10 倍以上悪く 0.05 を超える 383 個のうち 348 個を含む。長い run は 6 刻みの塊を 48 刻みごとに見るだけで、台形則の run は 100 区間の環状系で 4〜6 % 遅くなる。モデル形式 `"0.21"`・`summary.json` の `solver`・`benchmarks/work_counts.json` は変えていない。

### Bug Fixes

* **core:** 台形則の実行の始まりを、実行の前の最初の 2 刻み（`t = 0` から台形則で 2 刻み）で試すようにした。静止や初期値からの始まりで、`t = 0` で値や傾きが始まりに合わない電源が、刻みよりずっと速いモードや、回路が代数的に決める量（理想電圧源に並ぶコンデンサの電流、理想電流源と直列のインダクタの電圧）を動かすと、台形則の安定関数が無限遠で −1 に近いために、その誤差が符号を変えながら減衰せずに残っていた（1 MΩ の漏れをもつインダクタを正弦の電流源で静止から駆動する回路で、50 µs の最後の 20 行が、2S-DIRK の h/50 に対して列の最大値の 1.5e5 倍、位相 0 の電流源で 0.46 倍）。試しは、モデルから作った 2 つ目の回路で行うので、その状態・機械や制御の記憶・カウント・イベントは実行に一切届かない。未知数と、`V(...)`・`I(...)` の出力列のそれぞれで、交番 `|x2 − 2 x1 + x0| / 4` がなめらかな変化 `|x2 − x0| / 2`（同じ種類の最大値の 5 % 以上）を上回る（比が 1 を超える）ものがあれば、`t = 0` の次の刻みを後退オイラーの半刻み 2 つにする。整合した始まりでは半刻みを取らず、取らないときは、試しのない実行と行・events・警告・カウントがビットまで同じである（例 47 個とベンチマーク 3 個を台形則にした 50 モデルで確認。機械・負荷・制御を含む）。変わるのは台形則で半刻みを取った実行だけで（例では 3 個）、そこでは `summary.json` の `solver` の数も変わる。上の 4 回路は 1.5e5 → 0.025、0.46 → 2.5e-5、1.0e5 → 0.018、1.0 → 0.018 になり、乱数回路 2,480 個では、2S-DIRK の 10 倍を超えて列の最大値の 0.05 を超える誤差のものが 144 個から 47 個に減り、増えたものはない。比が 1 未満の始まりと、量が index 3 の回路は直らない（docs/capabilities.md）。2S-DIRK（既定）、制御 DLL のあるモデル、モデル形式 `"0.21"` は変えていない。
* **model:** 警告 W188（`zero_state` のキャパシタンスの電圧が 0 に落ちる衝撃）の判定を、「両端が保つ枝でつながる」から「保つ枝と同じ閉路（二重連結成分）にある」に改めた。`zero_state` のキャパシタンスが直列（2 個・3 個）や、中性点を抵抗で接地した星形、複数の部品が中性点を共有する形で閉路を作るとき、また `cccs` のセンスポートを挟むときに W188 が出ない見逃しが直る。逆に `exclude` のキャパシタ（`initial_voltage_v` が 0）・負荷のキャパシタンスは 0 V の枝として扱い、`zero_state` のキャパシタンスと並ぶだけで出ていた偽の W188 と、抵抗 0 の閉じたスイッチで短絡されたキャパシタンスの偽の W188 が消える。`exclude` で 0 V でない電圧を保つ枝（`initial_voltage_v` が 0 でないキャパシタ、電圧源）との閉路は従来どおり W188。診断コードと hint は変えず、`work_counts.json` も変わらない。残る限界：t = 0 で 0 V の `exclude` の電圧源は保つ枝とみなす。理想変圧器・変換器・機械は保つ枝としない。
* **core:** 台形則で `t = 0+` の区間を広げた（W222）ときの `t = 0` の行を、2S-DIRK と同じ 1 段（`t = 0` の前の状態から解く）の解にした。従来は、1 段目が残した（ずれた）状態に対する 2 段目（導関数をそろえる段）の解が行に出ていて、vcvs の出力に並ぶコンデンサの電流が、数 µA であるべきところ 1.9e6 A になっていた（再現回路、時間刻み 10 µs）。`t = 0` の次の刻み（後退オイラーの半刻み 2 つ）はその導関数を読まない。制御も機械もない回路では、行 1 以降はビットまで同じである。`t = 0` の制御の入力と外部 controller への測定値、定常の検査（W220 の値）は、出力するのと同じこの行を読むようになり、それらのある回路では、機械の反復の出発点とあわせて、行 1 以降も丸め程度から 1e-5 程度（列の最大値に対する比）まで変わり得る。区間を広げた台形則の `t = 0+` は、行のために 2 段目を先にもう 1 回解くので、`summary.json` の `solver.solves` などの数は変わり得る（回路によって数回から数十回）。広げない `t = 0+`、2S-DIRK（既定）、モデル形式 `"0.21"` は変えていない。
* **core:** 電流を読む従属電源（`ccvs`・`cccs`）が別の従属電源の出力を読む鎖で、丸めを定常からのずれと見て出ていた偽の W220 を直した。直流の部分の W220 の物差しで、電流を読む段は集まりのインダクタの電流だけを使い、前段が駆動する集まりのスケール（`driven`）を伝えていなかった（v0.33 系の「従属電源の鎖もたどる」は電流を読む段に当てはまらなかった）。センスポートの節点のコンダクタンス（2 節点の小さいほう）に前段の `driven` をかけた値も物差しにする（集まり内の最大のコンダクタンスではなく、ノードごと）。1500 V の母線から `vcvs`・`vccs`・`ccvs`・`cccs` の 4 種で、2 段の 4 × 4 通り × リンク 1 Ω・1 kΩ × 刻み 1・10・50 µs × 2 方式と、3 段の 64 通りで偽の W220 が 0 になる（直す前は電流を読む 2 段目の 16 通りがすべて、3 段は 64 通り中 48 通りで出ていた）。2 kA の横の 10 mA を読む `ccvs` 1 kΩ からリンクを経て `cccs` が読む回路で、出力を 0.3 %・3 %・30 % ずらすと従来どおり W220 が出る。同じ集まりのリンクと別の枝に 1 mΩ があっても出る。例 53 件の警告・事象・`result.csv` と `benchmarks/work_counts.json` は変わらない。残る限界: キャパシタだけ・インダクタだけのリンクを挟む鎖は今までどおり追わない。センスポートのノードから gnd への小さな抵抗は大きなコンダクタンスとして数える。従属電源がフィードバックの輪を作るときは、パスごとに物差しが膨らんで見逃すことがある（電圧の輪には元からある）。

### Documentation

* **docs:** `docs/capabilities.md` と `docs/model.md` の、台形則で C の電流の交番が増える条件の記述を直した。「`vcvs` の制御が自分の出力の節点を読む」は必要でも十分でもなかった（読まなくても増え、理想電圧源の節点を読むだけなら増えない）。正しい条件は、C の電圧が代数的に決まり、その電圧が別の代数的な微分を含む回路（DAE index 3）で、増え方は 4Ca/h、種は動作・始まり・半刻みのどれでもよく、刻みを小さくしても止まらない。`docs/numerical-method.md` の「The step after an action」にその仕組みと、半刻みが効かない理由、W225 の見張りを足し、診断の表を `W220–W225` にした。
* **docs:** 設計判断 ADR 0002「台形則の index 3 回路の増大交番は手法の限界として残し、W225 で警告する」を足した。
* **docs:** 設計判断の記録（ADR）を `docs/adr/`（英語）で始めた（README、テンプレート、0001「設計判断を ADR で残す」）。ソルバー・数値解法、モデル形式、公開している入口、リリースの手順、あえてやらない限界についての判断を、同じ変更で足す。過去の判断はさかのぼって書かない。AGENTS.md・CONTRIBUTING.md・PR のテンプレートに、ソルバー・部品の式を変える前に影響と比べ方を出して了承を得ること、既存のテストの期待値・許容差・記録ファイルを通すためだけに変えないことを足した。AGENTS.md のリリース手順の細部は `docs/releases.md` の「Making a release」へ移した。コード・結果・モデル形式は変えていない。

## 0.34.0 (2026-12-17)

モデル形式は `"0.21"` のまま。`summary.json` の `solver` と `benchmarks/work_counts.json` は変えていない。

### Bug Fixes

* **core:** E208 の step 3（`ρ(|A⁻¹|E)` のべき乗法）が、予算を使い切ったときの最後の比 `‖y‖∞/‖x‖∞` を ρ として判定に使っていたのをやめた（公開 issue #27）。その値は ρ の上界でも下界でもなく、ρ が `1/(8ε)`（約 5.6e14）の 1.02〜18 倍の行列を通し（ρ が 2 つあり、大きいほうの固有ベクトルの成分が小さいとき。3 元で 300 回、2,003 元で 12 回）、ρ が 0.95〜0.999 倍の行列（Jordan 型）を E208 で止めていた。判定は、計算した `|A⁻¹|E` の保証された区間 `[lower, upper]` だけで行う。`upper` が限界以下なら unique、`lower` が限界を超える（または NaN）なら E208（`condition` は `lower`）、どちらでもなければ inconclusive とする。`hi − lo ≤ 1e-3·hi` での打ち切りもやめた。毎反復で 3 本のベクトル（`x`、前反復で比が限界を超えた行に切った `x`、`x²`）を掛け、下界は部分不変性（`M ≥ 0`、`v ≥ 0`、`Mv ≥ αv` ならば `ρ(M) ≥ α`）で、上界は `x²` の Collatz–Wielandt で得る。反復 1 は従来と同じ費用で、可約な集合（従属電源がネットワークを読む形）は 2 回、そのほかの合成行列・study・テストはすべて 4 回以内で確定した。予算は明示 `|A⁻¹|` が 300 → 100 回、solve が 12 → 32 回。dense solver は集合の大きさによらず明示 `|A⁻¹|` を使う。可約な大規模回路の run 全体で 9.5 s → 0.10 s（1,901 元）、2.5 s → 0.55 s（5,003 元、solve）で、1 反復で確定する回路の時間は変わらない（0.988〜1.014）。E208 の `condition` は保証された下界になる（study の 10 件で従来より大きく出る）。24,000 run の study（17,600 と near 6,400）は status・code・components が v0.33.1 と同じで、examples と benchmarks の 50 モデルは `result.csv`・`events.csv` がビットまで同じ。
* **core:** 判定できなかった因数分解（予算内に上下界が限界の両側に残った）は、止めずに解を使い続け、新しい警告 **W224** を、step と `t = 0+` では 1 run に 1 件、dc・phasor 定常解・scan ではそれぞれ別に 1 件出す（件数、最初の時刻、未知数、`[lower, upper]`、集合の大きさ、反復数）。step・`t = 0+` の第 2 解と regular α・dc 定常解・phasor 定常解・周波数 scan のすべてで同じ符号で、`t = 0+` の幅を広げる試行は採用された ε の因数だけを数え、scan は行を空にせず（W193 とは別）周波数を 10 個まで挙げる。スレッドの数によらず、`(時刻, part の番号)` が最小のものを報告する。テスト用の `unique::with_budget` で予算を下げて確かめた（`sim/inconclusive_tests.rs`）。`Solver::factor_unique{,_reusing}` は判定不能を戻りの出力引数で返す。

### Build・CI

* リリースの workflow（`release.yml`）の先頭に job `verify` を足した（公開 issue #28）。タグが `vX.Y.Z` の形で、`Cargo.toml`（workspace と各 crate）・`CITATION.cff`・`CHANGELOG.md` の版と合い、その commit が `main` の祖先で、ruleset `main` が `ci.yml` の 10 ジョブを GitHub Actions から必須にしたままで、10 ジョブそれぞれが、まさにその commit での `ci.yml` の push か手動の run で `success` で完了していることを `scripts/verify_release_ref.py` で確かめ、通らなければ何もビルドしない（回避の入力はない）。`docs/releases.md` に「What each part guarantees」（attestation・`verify`・2 つの ruleset が何を保証するか、残る限界、`git merge-base --is-ancestor` による検証者の確認）を足した。ruleset は変えていない。

## 0.33.1 (2026-12-17)

モデル形式は `"0.21"` のまま。公開 issue #26 の修正 1 件のみ。結果・`benchmarks/work_counts.json` は v0.33.0 とビットまで同じ。

### Bug Fixes

* **core:** `run_fixed` の call generation を 32 bit の packing から 64 bit の単調増加カウンタに分け（task 数は別のスロット）、ちょうど 2^32 回の fixed call を対象外のまま見逃した worker が新しい call を既に見たものと誤認して `pending` が永久に残る経路をなくした（#26）。結果・`work_counts.json` は変わらない。

## 0.33.0 (2026-12-16)

モデル形式は `"0.21"` のまま。高速化の 3 件（#19・#22・#24）を入れ、公開リポジトリの `main` とタグ `v*` を ruleset で守った（#12）。#22 は control ブロックを読込み時に 1 回、平坦な実行プログラムに compile する。#19 は、スレッドで解く step の part の引き渡しを 1 step 1 回にし、part ごとの switching step の割り当てをなくす。#24 は、part ごとの switching event 数を決定的に数えて group を作り直す。**どのモデルでも結果（行・events・counts）は v0.32.0 とビットまで同じで、スレッドの数と group の分け方にもよらない**（`benchmarks/work_counts.json` も変わらない）。以下は各項目の詳細。

### Features

* **cli:** `summary.json` の `timing` に `part_balance`（追加のキー、`format_version` は `"1"` のまま）。部分ごとに動作を解く step を 2 スレッド以上・1 スレッドあたり 3 part 以上で、スレッド数が変わらない間（`ThreadChoice` の保持中か `OPENKEITO_EXACT_THREADS`）に 1 step でも解いた run だけが書く（1 part、1 スレッド、1 スレッドあたり 3 part 未満（8 part を 4・8 スレッド）、動作のある step を回路全体で解く run、スレッド数を測っているだけの run では、`null` でなくキー自体がない）。`weights`（最後の step の group を作った重み: `"work"` か `"events"`）、`regroups`（event で group を作り直した回数）、`windows`（数えた 512 step の窓の数）、`last_group_loads`（最後の窓の後の各 group の負荷 Σ work × (1 + 4 × event/step)）。`solver` の外なので `work_counts.json` は変わらない。`OPENKEITO_THREAD_LOG` で group の作り直しも標準エラーへ 1 行出す（書き込みの失敗は無視し、標準エラーが閉じていても run は止まらない）。`openkeito-core` に `PartBalanceReport` を公開した。

### Documentation

* 公開リポジトリの `main` とタグ `v*` を ruleset で守った（#12）。`main` は削除・force-push を禁じ、`ci.yml` の 10 ジョブ（GitHub Actions から）の通過を必須にし、bypass は Repository admin が PR を merge するときだけ。タグ `v*` は削除と別コミットへの移動を禁じる（bypass なし）。リリースのコミットはまず `release/vX.Y.Z` に push し、CI が通ってから `main` へ fast-forward する手順と、緊急時の bypass の方針を `docs/releases.md`（新しい節「Protection of `main` and the tags」）に書き、`CONTRIBUTING.md`・`SECURITY.md`・`AGENTS.md` から参照する。脆弱性の非公開の報告（private vulnerability reporting）も有効にした。

### Performance Improvements

* **perf(core):** part ごとに解く switching step（`interpolated`、`sim/each.rs`）を、割り当てなしにする（Refs #19）。step ごとに作っていた diode の状態・電流、`settle` が試した状態の列（平坦な 1 本のベクトルにした）、変わった・反転した diode の添字、イベントの名前の列、`boundary_other` の作り直しのときの link の entry、因数分解のたびの密行列のコピー・pivot・作業ベクトルを、part が持って使い回す。置き換えた因数は `PartLu::spare` に残し、次の因数分解はその `lu`・`perm` とスレッドの組み立て行列・作業ベクトルの中で行う（`Lu::factor_reusing`。演算とその順序は `Lu::factor` と同じ）。疎行列の因数（faer）と `SwitchEvent::component` の `String` は変えない。結果の行・events・counts はビットまで同じ（`examples/`・`benchmarks/models/`・計測用の 8 モデルの 58 モデルで 1 スレッドと 8 スレッドの `result.csv`・`events.csv`・`summary.json` を比べた）で、`benchmarks/work_counts.json` は変わらない。8 台の PWM インバータ（`pwm_inverters_8_divided.json`、20 µs・0.06 s）で割り当ては試作で約 727 000 回から約 460 000 回に減り、試作の交互計測（7 回の中央値、P コア）では 1 step の時間が 1 スレッドで 0.905〜0.910 倍、8 スレッドで 0.900〜0.946 倍（docs/performance.md の「Steps of a part without allocation」）。リング・IEEE 39 母線は ±1 % 以内。
* **core:** 部分ごとに動作を解く step をスレッドで解くとき、`interpolated` で毎 step ゼロ交差を探すか制御信号を読む part がある回路（回路全体が動作のない step が来ない: `Each::never_quiet`、読込み後に 1 回決める）では、part の引き渡しを 1 step 1 回にした（#19）。これまでは格子点だけを先に引き渡し、time-loop のスレッドが全 line の電流を計算してから残りを引き渡していた。何も起きない part も他の part と同じタスクで step を解き、自分の line 端の電流を自分で読む（time-loop のスレッドが両端を一度に読むのと同じ標本・同じ位置なので、行・events・counts はビットまで同じ）。1 スレッド（プールなし、またはスレッド数の探索が 1 スレッドを測る step）・`grid`・動作のない step があり得る回路は従来の 2 回のまま（1 スレッドでは 1 回にすると 0.7〜5.4 % 遅かった）。変更前との交互計測（`codegen-units = 1`、7 回の中央値）で、8 P コアの 300・1000 母線の環が 0.738・0.745 倍、全 24 コアの 16 スレッドで 0.700・0.689 倍、`auto` で 0.623・0.695 倍、IEEE 39 母線系統が `auto` 分割で 0.79〜0.81 倍、`every_line` で 0.49〜0.59 倍（8 スレッドで 1 スレッドより速くなった）。1 P コアは 0.995〜1.002 倍、全 part が制御信号を読む 8 台の PWM インバータは経路が同じで 0.98〜0.99 倍（ばらつきの内）。8 P コアで part の仕事の合計が 1 スレッドより増える割合は 1000 母線の環で 25 → 17 %、300 母線で 53 → 45 %、IEEE で 41 → 33 %・194 → 120 % に下がり、time-loop のスレッドが単独で動く時間は 1000 母線の環で 26.1 → 8.1 µs/step。増分の大半はコア自体（クロック・共有キャッシュ・帯域、2.5〜8.6 %）ではなく、part のタスクごとにほぼ一定のコア間のデータ移動（1 タスク 1.1〜1.9 µs）であることと、効かなかった案（part の解ベクトルの私有化・line オブジェクトの 128 バイト整列・時刻の書き込みを part のスレッドへ移すこと・mimalloc）を docs/performance.md の「One hand-over per step on the threads」に記録した。例 47 件・ベンチマーク 3 件・計測用 8 件の 1・8 スレッドで変更前とビットまで同じで、`benchmarks/work_counts.json` は変わらない。
* **core:** 部分ごとに動作を解く step（`sim/each.rs`）の group を、part ごとのスイッチング event 数で重み付けして作り直す（#24）。静的な `work`（未知数 + 素子数）はスイッチの多さを見ないので、キャリア周波数の違う PWM インバータが多数並ぶモデルでは、重い part が 1 つの group に集まって毎 step を遅らせていた。スレッド数が変わらない間、各 part のタスク内で `events` の増分を part 専用の 128 バイト整列のスロットに数え（時計は読まない）、512 step の窓の終わりに重み `w_p = work_p × (1 + 4 × e_p)`（`e_p` は窓内の event 数 / step）で `groups_of` を作り、予測される最大の group の負荷が現在の group の 0.9 倍未満のときだけ、窓あたり最大 1 回 group を替える。有効なのは 1 スレッドあたり 3 part 以上のときだけ（1〜2 part / スレッドではその step で一番重い part が決め、組み替えで減らせない。hybrid の全コアの `auto` では悪化した）。組み替えで `ThreadChoice` を探索し直さず、スレッド数が変わったときの group と次の探索の候補（`ladder_of`）は学習した重みで作る。探索中とスレッド数の変化で窓は捨てる。group は「どのスレッドがどの part を解くか」だけを決めるので、結果の行・events・counts はビットまで同じ（ランダムな 40 回路で 2 step ごとに group を作り直す試験を加えた）で、`benchmarks/work_counts.json` は変わらない。v0.32.0 との交互計測（`codegen-units = 1`、7 回の中央値、8 P コア）で、キャリアの違う 16〜32 台のインバータの環は固定 4・8 スレッドで 0.833〜0.943 倍、`auto` で 0.846〜0.933 倍（group の作り直しは各 run 1 回）。1000 母線の環は作り直し 0 回で 0.984〜0.996 倍、作り直しのないモデルは 0.98〜1.02 倍。benchmark の 8 インバータを 8 スレッドで解く場合は 1 group 1 part で、その step で一番重い part が決めるので、group 分けでは減らせない（docs/performance.md の「Groups of parts by their switching events」）。
* **perf(core): control ブロックを実行プログラムに compile する（#22）。** 評価計画を、読込み時に 1 回、平坦な node 列に compile する。`constant`・`gain`・`sum`・`product`・`quotient`・`comparator`・`limiter`・`dead_band`・測定・`initial_value`・`step`・`ramp`・`sine_wave`・`triangle_wave` は入力の添字とパラメータを持つ node として信号へ直接書き、状態を持つブロック・変換・DLL などは従来どおり `Block` を呼ぶ。node とブロックの `evaluate`/`preview` は同じ関数を同じ演算順で呼ぶ（FMA・結合律の変更・係数の事前結合なし）ので、値・ループの反復数・イベント・結果・E250/E251 のブロック名と信号名は変わらない。`interpolated` の preview は、最後の格子点の信号を 1 回コピーして preview を持つブロック（`Block::has_preview`）だけを計算する。切替フラグはなく、従来の経路は試験の参照実装（`evaluate_reference`・`preview_reference`）としてだけ残し、差分テストが値・エラー・preview を `f64::to_bits` で比べる。同じ機械（Windows、P コア固定）で v0.32.0 と交互に測った中央値は、332 ブロックの `control_s` が −18 %（`run_s` は 1 スレッドで −3 %、4〜8 スレッドで −4〜5 %）、8 台の PWM（`interpolated`）の `run_s` が −26〜30 %（1 スレッド、4〜8 スレッドとも）、`load_step` −11 %、`load_frequency` −8 %、`data_center` の `control_s` −2 %。制御ブロックのないモデルは同じコードで、`run_s` の差は ±1 % 以内（docs/performance.md）。
* **core:** `detail_timing` の計測に `timing.control_preview_s`（preview の時間。64 回に 1 回計って 64 倍）と `timing.control_preview_calls` を足した。`control_s` はこれまでと同じで、どちらも `summary.json` には出さない。preview はプールのスレッドから並列に呼ばれるので、`detail_timing` が無いときは共有のカウンタに何も書かない。

## 0.32.0 (2026-12-15)

モデル形式は `"0.21"` のまま。高速化の 4 件（#18・#20・#21・#25）を入れ、#23（sparse 因数分解の triplet/CSC の再利用）は実測で効果が小さいとして見送り、計測の内訳を docs/performance.md に記録した。あわせて、スレッドのプールがコア不足のときに桁違いに遅くなる問題と、Windows で `"auto"` がプロセスの affinity マスクを見ない問題を直した。**機械（同期機・誘導機）を含むモデルは、結果が収束 tolerance の桁で変わる**（#21）。**機械を含まないモデルの結果は v0.31.0 とビットまで同じ**で、`--result-format` の既定の `csv` も例のすべてでバイトまで同じ。**Rust の API が変わる**（`RunOptions` ほか、次の節）。以下は各項目の詳細。

出力文書の `format_version` は `"1"` のまま（足すだけ）。結果の行を 8 バイト/値のバイナリファイル（OKBIN v1: `result.okbin`・`scan.okbin`）に書く `--result-format binary` を足した（#25）。既定は `csv` で、例のすべてで CSV はこれまでとバイトまで同じ。buck 10 kHz・1 s（1 000 001 行 × 6 値）では、ファイルが 101 MB から 48 MB に、`timing.output_s` が 0.53 s から 0.023 s に、`openkeito run` の全体が 0.73 s から 0.22 s になり、Python で読む時間は 1.84 s（`metrics.read_result`）から 6.7 ms（`load_result`）、`mmap=True` なら 0.1 ms になった（docs/performance.md）。追加した外部 crate は 0、`unsafe` も 0。**Rust の API が変わる**（次の節）。**同期機・誘導機を含むモデルでは、結果が収束 tolerance の桁で変わる**（#21、次の節）。

### ⚠ BREAKING CHANGES と移行

* **cli（Rust の API、#25）。** `RunOptions` に `result_format: ResultFormat` が加わった（`..RunOptions::default()` で作っているコードはそのまま動く。全フィールドを書いているコードには `result_format: ResultFormat::Csv` を足す）。`batch::run_cases`・`batch::run_batch_texts`・`batch::run_batch_file` は最後の引数に `ResultFormat` を取る（今までの動きは `ResultFormat::Csv`）。`Table`・`RESULT_FILES` は公開していない。

* **core（同期機・誘導機を含むモデルの結果、#21）。** 機械が 1 刻みの各 stage で最初に使う dq 電流の予測（guess）を、直前 3 点の放物線から、等間隔に並ぶ最大 8 点の多項式（次数は直近 2 点の逆予測誤差が最小のもの、最大 5 次）に替えた。収束判定（`TOLERANCE` 1e-9・`VOLTAGE_TOLERANCE`・Broyden の感度）と受け入れる解の条件は変えていないので精度の契約は同じだが、**guess が変わるため、機械を含むすべてのモデルで結果がビットでは一致しなくなる**（変化は収束 tolerance の桁。試した例・ベンチマーク・pandapower の変換モデル 26 件で、列のピークに対する相対差は最大 1.9e-7（case118 の負荷変化）、case9・39 は 3.3e-8 以下、付属の例（機械単体・軸・誘導機・AVR）は 9.4e-9 以下。tolerance を 1/100 にした参照解に対する誤差は以前と同じ桁）。`benchmarks/work_counts.json` は書き直した（下の「Performance Improvements」）。機械を含まないモデルの出力は変わらない。結果の CSV をバイトで比べている回帰（保存した基準値）は、収束 tolerance の桁の許容つきで比べ直すこと。

### Features

* **cli・py・mcp:** `openkeito run`・`scan`・`batch` に `--result-format csv|binary`（既定 `csv`）。`binary` は `result.okbin`（`scan` は `scan.okbin`）を書く。24 バイトの固定プレフィックス（`magic` `OKBIN\r\n\x1a`、`binary_version` 1、`flags` 0、ヘッダの長さ、列数 1 + C、`data_offset`）、UTF-8 の JSON ヘッダ（`format` `openkeito-result-binary`、`format_version` `"1"`、`kind`、`axis`、`columns`＝`result.columns` と同じ `name`・`kind`・`unit`・`target`）、8 の倍数への 0 詰め、行ごとに `[axis, 列 0, …]` のリトルエンディアン f64。行数は書かず（seek で戻らない一方向の書き出し）、ファイルの長さから決まる。欠けた値（スキャンの特異な周波数）は quiet NaN `0x7ff8000000000000`。行は 64 KiB のまとまりにして 256 KiB のバッファへ書く（ファイル操作は `fault::check` を通り、故障注入の試験がある）。形式は docs/model.md の「Binary result files」。
* **cli:** `summary.json` の `result` に `result_format`（`"csv"` か `"binary"`）と `binary_path`（`string | null`）が加わる。`binary` では `csv_path` が `null`、`csv` では `binary_path` が `null`（ディレクトリに書かない run は両方 `null`）。既存のキーの削除・改名・型の変更はなく、`format_version` は `"1"`。ヘッダの `format` の定数 `RESULT_BINARY` は `output.rs` と `python/openkeito/_output.py` で揃え、`test_output_format.py` が一致を見る。`--force` は `result.csv`・`result.okbin`・`scan.csv`・`scan.okbin` をすべて消し、形式を替えて上書きしても古い別形式のファイルは残らず、どちらのファイルがあっても結果のあるディレクトリとして断る。
* **cli:** 書き込みに失敗した（E210）binary の run は、バッファに渡せなかったまとまり 1 つ分の行を `result.rows` に数えない。ただし本物のディスクフルでは、256 KiB の `BufWriter` に残っていた行がディスクに届かず、CSV と同じくファイルの行数が `result.rows` より少なくなり得る（行の途中で終わることもある）。シミュレーションの失敗（E200 など）は、失敗の前の行が端数なしでファイルに残る。
* **py:** `openkeito.run(..., result_format="csv", keep_rows=True)`・`scan(..., result_format="csv", keep_rows=True)`・`run_batch(..., result_format="csv")`。"csv" と "binary" のほかは、走る前に `ValueError`。`keep_rows=False` は行をメモリに持たない（ディスクに書いて `load_result` で読む）。
* **py:** `openkeito.load_result(path, *, mmap=False, allow_partial=False) -> Result`: 出力ディレクトリ（`summary.json` と `result.okbin`・`result.csv`・`scan.okbin`・`scan.csv` を見分ける）か 1 つのファイルを `Result` として読む。既定の `mmap=False` は `np.fromfile` で 1 コピーしてすぐ閉じる（Windows でファイルを消せなくならない）。`mmap=True` は `np.memmap` の 0 コピーの読み取り専用のビューで、`with` か `close()` で手放す。`Result.to_pandas(copy=False)` は値を共有する 2 次元配列から DataFrame を作る（既定は `copy=True` でこれまでと同じく別のコピー）。末尾が行の途中で切れたファイルや `summary.json` の `result.rows` と違う行数は、`allow_partial=True` でなければ `ValueError`。`metrics.read_result` も `.okbin` を読む（戻り値は同じ `dict[str, np.ndarray]`）。
* **mcp:** `run_model`・`scan_frequency` に `result_format`（既定 `"csv"`）。`"binary"` の予算の見積りは 8 バイト/値（CSV は 25）に JSON ヘッダ。`query_results` は `result.okbin`・`scan.okbin` を見分け、`np.memmap` と時間軸の二分探索で範囲を読む（同じ問いに CSV と同じ答え。端数の付いたファイルは最後の完全な行まで読んで `note` に書く）。`run_model`・`scan_frequency` はもう行をメモリに持たない（返すのは要約だけ）。
* **scripts:** `scripts/bench_binary_result.py`（CSV と binary の交互の run と Python の読み込みの計測）。
* **cli:** `summary.json` の `timing` に `thread_choice`（追加のキー、`format_version` は `"1"` のまま）。探索を実行した run だけが書く（1 part、`OPENKEITO_EXACT_THREADS`、`--threads 1`、動作のある step を回路全体で解く run、探索が終わる前に終わる短い run では、`null` でなくキー自体がない）。`candidates`（候補）、`guess`（最初の探索の出発点）、`threads`（最後の選択）、`searches`、`measured_steps`、`decisions`（最初の 8 回。`step`・`threads`・`us_per_step`・`stopped`）、`decisions_truncated`。`solver` の外なので `work_counts.json` は変わらず、`solver.threads` は今まで通り 1 step でも解いた最多スレッド数（選択ではない。docs/model.md に明記）。環境変数 `OPENKEITO_THREAD_LOG`（空と `0` 以外）で区間と決定を標準エラーへ 1 行ずつ出す（書き込みの失敗は無視する。標準エラーが閉じていても run は止まらない）。`openkeito-core` に `ThreadChoiceReport`・`ThreadDecision` を公開した。

### Performance Improvements

* **core:** 格子点ごとの `pre_step_changed` を、動作しうる要素（開閉器・事故・ステップ波形の電源・予定のある要素）の一覧 `Roles::steppers` だけに聞くようにした（#18）。要素は `Element::acts_at_steps`（既定 `true`、回路を組むときに一度だけ評価）で答え、一覧はモデルの順を保つ。debug ビルドでは一覧から外した要素にも聞き、動作すれば panic する。`rhs`・`advance` の一覧化は大きな線形回路で遅くなったので入れていない。出力はビットまで同じ（例 47 件・ベンチマーク 3 件・輪 10・100・1000 母線）。計測は docs/performance.md の「Elements asked at grid points」。
* **core:** `simulation.threads` が `"auto"`（や数の指定）のとき、分割した回路の動作のある step のスレッド数の探索（`each::ThreadChoice`）を実測コストベースで作り直した（#20）。CPU のトポロジー（P/E コア、SMT）は仮定せず、実測した step 時間・parts の work・run の step 数だけを使う。候補は 1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128（プール未満）とプールのうち、`groups_of` の最大グループの work が小さい数から減らない数を除いたもの。先頭 64 step は最上段で解き、アンカー（work の推定、最上段、1 の順）を測ってから、最良の 5 % 以内で最少の段へ歩く（下へは 5 % 以内なら、上へは 5 % 以上速いときだけ）。選択と次点が 10 % 以内なら両方を測り直し、2 回の小さい方で比べる。区間は 64 step 以上かつ数えた時間 2 ms 以上（最大 512 step、run が短ければ steps/40、32 step 以上）で、1 スレッドのように遅い候補は 16〜24 step で打ち切る。再探索は 16384 step ごと（現在の選択・最上段・1 から）。結果の行・events・counts はスレッド数に依らず 1 スレッドとビットまで同じ（探索中に 2〜3 step ごとにスレッド数を替える試験を加えた）。24 コア（8 P + 16 E）で、試作での最良の固定スレッド数に対する比は 19 モデルの幾何平均で 1.092 → 1.045（最悪 1.475 → 1.183）、1000 母線のリングは 1.147 → 1.023（16 スレッド）、500 step の短い run は 1.475 → 1.159（docs/performance.md）。`benchmarks/work_counts.json` は変わらない（`solver` の数を変えない）。

* **core:** 同期機・誘導機が stage ごとに必要とする追加の network solve を減らした（#21）。原因は、直前 3 点の放物線による 1 刻み先の dq 電流の外挿の打ち切り誤差（case39 の発電機で中央値 1.3e-8 pu）が収束判定 1e-9 の約 10 倍あり、機械が動いている区間のほぼ全 stage で「確認のためにもう 1 回解く」ことだった。guess を最大 8 点・最大 5 次の適応 order の多項式にし（`element/machines.rs` の `predict`: 直近 2 点の逆予測誤差が最小の次数、同点は低次、前回の次数が最新 1 点を 2e-10 未満で当てれば探索を省く、点が等間隔でなければ連鎖はそこで切れる）、追加 solve を、pandapower の case9・39・118 の負荷変化（50 µs、1 s）で −57〜−92 %（case9 34 776→2 708、case39 34 825→10 965、case118 36 384→15 529）、`transition_three_times` で 276 903→1 151、`machine_avr_governor` で 91 856→138、`torsional_shaft` で 56 228→3 969、`induction_motor_start` で 80 062→10 801、`synchronous_machine` で 21 351→1 791 にした。総 solve は機械のモデルで −24〜−49 %。1 P コア・交互の 7 回の中央値（変更後／変更前の時間）で、case9/39/118 の負荷変化 0.73〜0.80 倍、`transition_three_times` 0.68 倍、`torsional_shaft` 0.70 倍、`induction_motor_start` 0.74 倍、`machine_avr_governor` 0.78 倍、`synchronous_machine` 0.86 倍、`load_step` 0.94 倍、定常は 1.00〜1.01 倍（+1.3 % 以内）。`work_counts.json` の変わったケース（変更前は旧 record の値、変更後は新 record の値で、前者は Windows、後者は Linux で書いた。プラットフォーム間の差は許容に入れた: `synchronous_machine` 4、`torsional_shaft` 27、`induction_motor_start` 2 の許容を足し、`load_step`・`load_frequency`・`machine_avr_governor` は 2 に狭めた）: `transition_three_times`・`machine_avr_governor`・`synchronous_machine`・`torsional_shaft`・`induction_motor_start`（機械の guess）、`load_step`・`load_frequency`・`partial_initialization`（機械を含む。`voltage_dependent_load` の反復は変わらず、`load_step` の stage あたりの最大が 7→9）で `solves` と `operating_point_iterations`。他のケースの数は変わらない。tolerance・Broyden・`parts.rs`・`start.rs`・モデル形式は変えていない。イベント直後 50 ms の高周波の振動（case39・118 で 1 stage あたり約 1 回の追加 solve が残る）、`voltage_dependent_load` の反復（`load_frequency` 1 stage あたり約 2 回）は対象外。測定・見送った案（Broyden の再利用、Thevenin 応答の局所利用、予測残差の AR 補正）の根拠は docs/performance.md の「Order of the first guess of a machine」、方法は docs/numerical-method.md の「Operating points within a stage」。

### Bug Fixes

* **core:** スレッドの数よりコアが少ないとき、プールの待ちのループが桁違いに遅かった（v0.29.0 から）のを直した。呼び出し側も作業スレッドも yield せずに spin で待ち、待たれる側の要るコアを握っていた（`line_areas` を 1 コアに固定すると、v0.28.0 の 4.3 µs/刻みが 116 µs/刻みになった）。時間のループのスレッドが 1 回の呼び出しを 2^15 回（数百 µs）待ったらプールを混んでいるとし、それからは待ちのループが 64 回ごとに `std::thread::yield_now` を呼ぶ。コアが足りるときの速さは変わらない（はじめから毎回 yield すると IEEE 39 母線で 1〜2 % 遅くなる）。結果は変わらない。
* **core:** Windows で `"auto"`（と batch の既定の `--jobs`）が、プロセスの affinity マスクを見ずに論理プロセッサの総数を使っていたのを直した。`openkeito_core::available_threads()` を公開し、Windows ではプロセスのマスクのビット数を数える（`GetProcessAffinityMask` 1 つ。新しい crate は無し）。論理プロセッサが 64 を超えるときは 64 以下に留まる（std と同じ）。Linux・macOS の動きは変わらない。
* **mcp:** 拒否した `query_results`（未知の列、列数超過）が、Windows で `result.okbin` のメモリマップを掴んだままにして、あとの `run_model(force=True)` を失敗させていたのを直した。列名と列数はヘッダの段階で検査し、マップを使う区間は `try/finally` で手放す。

### Tests

* **cli:** macOS（Apple silicon）で 2 件の仕事量（`held_injection` の solves 4010→4011、`wecc_ibr` の solves 20011→20010）が記録と 1 回違ったので、solves に許容 2 回を置いた。記録の値は変えていない（docs/benchmarks.md）。
* **core・mcp・cli:** プールが混んだときの offer を時間に頼らず確かめる試験（Miri でも遅くならない）、affinity マスクの試験、拒否した問い合わせのあとにファイルが掴まれていないことを確かめる試験、binary ファイルの padding とヘッダの検査の試験を足した。

### Notes

* WebAssembly とブラウザのページは変わらない（CSV のみ。`wasm32` のビルドと `compare.mjs` は変わらない）。`events.csv`・`phasors.csv`・`batch-metrics.csv` と JSON の文書は常にテキスト。

## 0.31.0 (2026-12-13)

モデル形式は `"0.21"` のまま。検証済みのモデルを型 `ValidatedModel` と `PreparedModel` で表し、検証を通っていないモデルから回路を組めないようにした（#9）。Python の `metrics.harmonics` に IEC 61000-4-7 の位相と窓、三相の高調波の対称分を足し、batch のスレッドを起動できないときの panic を E302 にした（#8）。試験の土台として、出力の失敗の注入（#16）、metamorphic test と h・h/2・h/4 の収束次数（#10・#11）、solver の仕事量の記録（#15）を足し、リリースの配布物に SHA-256・SBOM・provenance の attestation を付ける（#14）。**Rust の API と、Python の `metrics.harmonics` の既定の窓が変わる**（次の節に移行の仕方）。コマンド・Python の run・WebAssembly・MCP の結果は変わらない（例の CSV は v0.30.0 とバイトまで同じ）。

### ⚠ BREAKING CHANGES と移行

* **model・core・cli（Rust の API、#9・#8）。** 移行の仕方をまとめる（各項目の詳細は「Library API」）。
  * `Loaded::model` は `ValidatedModel` になった。読むだけのコード（`loaded.model.simulation`、`&loaded.model` を `&Model` として渡す）はそのまま動く（`Deref<Target = Model>`）。読み込んだモデルを変えるときは `let mut model = loaded.model.into_model();` で取り出して変え、`ValidatedModel::new(model)` で検証し直す（エラーは `Vec<Diagnostic>`）。
  * `openkeito_core::component_nodes`・`openkeito_core::dll::check`・`openkeito_cli::topology_mismatches` は `&ValidatedModel` を取る。`Model` からは `ValidatedModel::new(model)?` で作って渡す。
  * `ConverterCircuit::block` は `Option<BlockedCircuit>` になった（ダイオードで止める変換器は `BlockedCircuit::Diodes { dc_nodes }`、E291 の変換器は `None`）。
  * `Simulator::from_model`・`from_model_in`・`FrequencyScanner::from_model` は `Model` を取ったまま残る。検証済みのモデルがあれば `Simulator::new(&validated)`・`Simulator::new_in(&validated, dir)`・`FrequencyScanner::new(&validated)` で、検証を繰り返さずに組める。
  * `openkeito_cli::batch::run_cases` は `Result<Vec<RunOutput>, Vec<Diagnostic>>` を返す。`Err` はスレッドを起動できないときの E302 で、case は走っていない。
* **py:** `metrics.harmonics` の既定の窓が IEC 61000-4-7 の窓になった: 矩形で、定格の `frequency_hz` が 55 Hz 未満なら基本波の 10 周期、55 Hz 以上なら 12 周期を、`start_time_s`（既定は最初の行）の行から取り、波形から推定した基本波に同期する（`synchronize=False` で定格の周波数のまま）。今までは最後の行（`end_time_s`）で終わる 1 周期（`cycles=1`）だった。`end_time_s` は解析区間の終わりで、区間が既定の窓より短ければ入るだけの整数周期の矩形窓に落とし、`window["note"]` に書く。`cycles` を与えるとその周期数（区間に入らなければ `ValueError`）。既定の次数の上限は 1 周期の行数の半分未満の最大（1 周期が整数の行でないときは前より 1 つ多い）。基本波の無い波形（最大の次数の 1e-9 以下）は `ValueError` でなく `thd` が NaN になり、`phase_reference="fundamental"` のときだけ `ValueError`。前と同じ値は、n 行で行 i に終わる窓なら `cycles=k, synchronize=False, start_time_s=t[i - n + 1], orders=range(1, min(50, (n/k − 1) // 2) + 1)` で得られる（docs/python.md の「From the earlier `harmonics`」）。振幅と THD の定義は変わらない。要件ファイルの `thd` はこの形で前と同じ窓（定格の周波数の `cycles` 周期、`at` の行で終わる）と次数で求め、値（60 Hz・250 µs・12 周期で前の式と 1e-12 以内）も判定も変わらない。モデル形式（`"0.21"`）と CLI・WebAssembly の出力は変わらない。

### Features

* **py:** 高調波の位相を IEC 61000-4-7（3.1）の定義で出す: x(t) = c₀ + Σ √2·C_h·sin(h·ω₁·(t − t_win) + φ_h)、φ_h = atan2(a_h, b_h)、進みが正、0° は窓の始まり t_win。`metrics.harmonics` の結果に `phases_deg`・`phasors`（C_h e^{jφ_h}）・`dc`・`window`（`start_s`・`end_s`・`periods`・`fundamental_hz`・`rows`・`iec`・`note`）・`phase_reference` が加わる。`phase_reference="fundamental"` で基本波を基準にした φ_h − h·φ₁（窓の始まりによらない）。振幅が最大の 1e-9 以下の次数の位相は NaN。基本波は 1 周期ごとの窓の基本波の位相の傾きから推定し（変化が 1e-12 未満になるまで）、定格の ±5 % の外なら定格のまま `note` に書く。行の整数倍にならない窓は、c₀ と 1〜50 次を窓の行に最小二乗で当てて次数を分ける（整数の行では DFT と同じ）。
* **py:** 三相の高調波の対称分 `metrics.harmonic_sequences`: 3 相を同じ窓（基本波は a 相から推定）で `harmonics` にかけ、次数ごとに零相・正相・逆相（a 相の位相の複素実効値）を出す。三相対称な波形では k 次で φ_b = φ_a − k·120° となり、5・11 次は逆相、7・13 次は正相、3 の倍数は零相。`phase_reference="fundamental"` では 3 相とも a 相の基本波を基準にする。どちらも `synchronize_to` で、基本波を別の波形（母線の電圧など）から推定できる。推定は定常で基本波のはっきりした波形を前提にし、減衰する直流や静止からの立ち上がりが窓にあると偏る（50 Hz ちょうどの 100 A に 30 ms で減衰する 80 A を足すと 50.013 Hz）ので、定常の区間から始めるか、電圧から推定するか、`synchronize=False` にする（docs）。`dft`・`sliding_phasor`・`sequence_components`・`sequence_series` と `phasors.csv` はモデルの約束（実効値、余弦、t = 0 で 0°）のままで、波形が定常で基本波が `dft` の定格の周波数のとき、同じ次数の高調波の位相は φ_h = ∠X_h + 90° + h·360°·f₁·t_win（docs/python.md）。
* **py:** 確かめたこと（`python/tests/test_metrics.py`）: 既知の和（1・2・5・7・11・13・23 次と直流、50・60 Hz と 49.8・50.3・60.5 Hz、窓の始まりを周期の整数倍からずらしたもの）の位相が 1e-8° 以内（測ると 2.2e-11°）、振幅が 1e-10 以内、推定した基本波が 1e-9 Hz 以内。49.9 Hz の三相対称な波形で 1・7・13 次が正相、5・11 次が逆相、3・9 次が零相（1e-9 以内）。6 パルスのダイオード整流器（400 V、50 Hz、1 mH、9 Ω と 0.1 H）の相電流の 0.25〜0.45 s で、numpy の FFT と位相が 1e-8° 以内（測ると 8.3e-12°）、5・11・17・23 次が逆相、7・13・19・25 次が正相（他方は 4.7e-4 倍以下）、φ_b − φ_a = −k·120° が 0.1° 以内（測ると 0.037°、ブリッジがわずかに非対称なため）。

### Bug Fixes

* **core:** `Simulator::from_model`・`Simulator::from_model_in`・`FrequencyScanner::from_model` は、`load_str` を通らないモデル（serde で直接読んだもの、コードで組んだもの）を、宣言した版が省いた既定を書き込まずに（`normalize` を通さずに）検証して組んでいた（#9）。`version` が `"0.21"` で `switching` を書かない降圧チョッパーは、ファイルから読めば `"interpolated"`、serde で読んで渡せば `"grid"` で走り、20001 行のうち 19980 行が違った。組む前に `normalize` を通す。`load_str` を通ったモデル（CLI・Python・WebAssembly・MCP はすべてこれ）の結果は変わらない。
* **cli:** `openkeito batch`（Python の `run_batch` も）で、batch のスレッドを起動できないと panic していた（#8）。新しい E302 の文書（`status` `failed`、`cases` なし、終了コード 2：出力フォルダを作れないときの E300 と同じく、走らせる前の失敗）を返す。スレッドは出力フォルダより先に作るので、case は走らず、出力フォルダは作られず、`--force` でも前の batch の結果は消えない（Python は `OpenKeitoError`）。hint は `--jobs` を減らすか `--jobs 1` にすることを書く。スレッドは `--jobs`、case の数、スレッドプールの上限（64 bit で 65535）の最小だけ起動し（今までは `--jobs` の数、最大 65535）、それが 1 本ならスレッドを作らず呼び出したスレッドで case を順に走らせる（今までは `--jobs 1` でも 1 本作っていたので、`--jobs 1` でも E302 になり得た）。`summary` の `jobs` は指定のままで、結果は変わらない。
* **cli:** `openkeito batch`（Python の `run_batch` も）で、case の `model.json` を書けないときの W300 が `batch-summary.json` にだけ入り、case の `summary.json` には入っていなかった（#16）。case の `summary.json` も書き直す（それも書けなければ前のまま）。
* **py:** モデルをパスで渡したとき、読めない・無い・UTF-8 でないファイルで `UnicodeDecodeError`・`FileNotFoundError` などの Python の例外を投げていた（#16）。コマンドと同じ E300 にする: `run`・`scan`・`run_batch` は `OpenKeitoError`（`check=False` の `run`・`scan` は終了コード 2 の失敗した結果）、`validate` と `topology` は `valid` が false の文書を返す。

### Library API

* **model:** 検証済みのモデルを表す `ValidatedModel` を足した（#9）。`ValidatedModel::new(model)` が、宣言した版が省いた既定を書き込み（`normalize`）、検証し（`validate`）、エラーがなければモデルを警告と一緒に持つ。作る経路はこれだけで（フィールドは private、`Model` からの変換・deserialize・書き換えはない。`compile_fail` の doctest で確かめる）、持っているモデルとして読める（`Deref<Target = Model>`）。`Serialize` はそのモデルとして書く。**`Loaded::model` は `Model` から `ValidatedModel` に変わった（BREAKING）**: 読むだけのコード（`loaded.model.simulation`、`&loaded.model` を `&Model` として渡すこと）はそのままで、読み込んだモデルを変えるときは `loaded.model.into_model()` で `Model` を取り出し、変えてから `ValidatedModel::new` で検証し直す。`load_str` と `parse_str` の結果は変わらない。
* **core:** 検証済みのモデルから組む入口 `Simulator::new(&ValidatedModel)`・`Simulator::new_in(&ValidatedModel, dir)`・`FrequencyScanner::new(&ValidatedModel)` を足した（#9）。モデルをもう一度検証せず、写しも作らない。`Simulator::from_model`・`from_model_in`・`FrequencyScanner::from_model` は `Model` を受け取ったまま残り、`ValidatedModel::new` を通してからこれらを呼ぶ（`FrequencyScanner::from_model` は今までどおり、`frequency_scan` の無いモデルでは検証の診断のあとに E190 を返す）。コマンド・Python・WebAssembly・MCP の run と scan はこの入口を使い、検証は読み込みの 1 回だけになった（組み立ての時間 `timing.build_s` は、100 母線の輪の pi 線路で 3.88 ms から 2.21 ms、`double_circuit_line` で 3.76 ms から 0.24 ms になった。P コア 1 個で 7 回の最小）。**`openkeito_core::component_nodes`・`openkeito_core::dll::check`・`openkeito_cli::topology_mismatches` は `&ValidatedModel` を取る（BREAKING）**: 無効なモデル（たとえば E135 のベクトル群）を渡すと `component_nodes` が panic していた経路が、型で閉じる。`Model` からは `ValidatedModel::new(model)?` で作る。
* **model:** `ValidatedModel` は、検証で分かってソルバーが使う値を、検証したときに 1 度だけ求めて持つ（#9）: 変換器の制御ブロックを足したモデル（`expanded()`）、ブロックを評価する順（`evaluation_plan()`）、`synchronous_machine` の軸と発電機の質量（`shaft(i)`）と、ソルバーだけが部品やブロックの種類の分かれ目で引く `expression` ブロックのコンパイルした式・`bergeron_line` のモード・`three_phase_transformer` のベクトル群（種類の違う番号では panic するので、ドキュメントには出さない）。core はこれを読むので、検証を前提にした `expect` 6 件と `unreachable!` 1 件が core からなくなり、変換器のブロックを足したモデルを作るのも、読み込みと組み立てを合わせて 3 回から 2 回になった（検証の中の 1 回と、持っておく 1 回）。値を求められないこと（検証の穴）は、回路を組むときではなく、モデルを読むとき（`load_str`・`ValidatedModel::new`、fuzz の対象）に分かる。そのため、検証に穴があれば、今までは `run` と `scan` だけが panic したところで、`openkeito validate`・Python と MCP の `validate` も panic する。ベクトル群の種類 `VectorGroupKind` と `VectorGroup::kind` を足した。**`ConverterCircuit::block` は `Option<BlockedCircuit>` になった（BREAKING）**: ダイオードで止める変換器は、そのダイオードがつながる直流のノードを `BlockedCircuit::Diodes { dc_nodes }` に持つ。`"blocked_behavior": "diodes"` で `dc_nodes` の無い grid-following 変換器（E291）には回路が無く、`converter_circuit` は `None` を返す。
* **core:** 制御 DLL を読み込んでブロックと比べ終えた検証済みのモデル `PreparedModel` と、それから回路を組む `Simulator::prepared` を足した（#9）。`PreparedModel::new(&validated, dir)` が DLL を読み込み、比べ（E321・E323〜E327）、読み込んだ DLL を呼び出しの間隔と一緒に持つ。`Simulator::new_in` はこれを通り、`dll::check` は同じものを作って捨てる（今までは読み込んで比べる関数が `check` と実行のために 2 つあった）。そのため `openkeito validate` も、実行と同じく、モデルのすべての DLL を同時に読み込んでから解放する（今までは 1 つずつ読み込んで解放していた。診断は変わらない）。`PreparedModel` は機能 `dll` の有無によらず `Send` でも `Sync` でもない。DLL の比較を前提にした `expect` 3 件と `unreachable!` 2 件が core からなくなった。DLL を呼ぶ時と順は変わらない。
* **cli:** `openkeito_cli::batch::run_cases` は `Vec<RunOutput>` ではなく `Result<Vec<RunOutput>, Vec<Diagnostic>>` を返す（スレッドを起動できないときは E302）。呼び出すコードは直す必要がある（#8）。

### Tests

* **cli:** 出力の失敗を決まった形で起こす注入点 `fault::check`（このクレートのテストのビルドだけで働き、ほかでは何もしない）と、その下の試験（#16）。出力フォルダや結果ファイルを作れない（E300、終了コード 2、何も走らない）、書いている途中でディスクが一杯になる（E210、終了コード 1、`summary.json` は失敗と、ファイルに渡した行数を書く。注入はファイルのバッファの上なので、本物のディスク満杯では CSV がそれより短くなりうることは試していない）、`events.csv`・`phasors.csv`・`summary.json` を作れない・書けない・名前を変えられない（E300、終了コード 1、`summary.json` は残らず、一時ファイルも残らない）、`--force` で古い結果を消せない（E300、終了コード 2、`summary.json` が先に消える）、run と batch の途中の panic（`summary.json` も `batch-summary.json` も残らない）、batch の集計ファイル（作れない・書けない）・case の `model.json`（case に `summary.json` が無いときも）・古い `model.json`、`topology.json`、batch のスレッド（E302 の試験もこの注入点に移した）。コマンドでは、途中で切れた・空の・UTF-8 でない・無い入力（run・scan・batch・validate・topology のどれも終了コード 2 で E001 か E300、出力フォルダを作らない）、ファイルを指す `--out`、消せない古い結果。Python と MCP では、ファイルを指す `out`・消せない古い結果・途中で切れたモデル（E300・E001）と、MCP の UTF-8 でないモデル（tool error）を確かめる。
* **cli:** 代表のモデル（例 47 件と `benchmarks/models/` の 3 件: 100 母線の輪の pi 線路・進行波線路で全線路で分けたもの・線路でつないだ PWM インバータ 8 台）の solver の仕事量（`summary.json` の `solver` の回数: factorizations・solves・resolves・反復・split steps など、と `event_count`）を、記録 `benchmarks/work_counts.json` と比べる試験（`tests/work_counts.rs`、#15）。回数は build・スレッドの数・機械によらないので、減っても増えても落ち、`OPENKEITO_BLESS_WORK_COUNTS=1` で書き直す。初等関数の最後の桁で反復の止まる所が動く 7 件（Windows・Linux・WebAssembly で 5 件が 1〜23 回、macOS（Apple silicon）でほかの 2 件が `solves` 1 回）だけ、`solves` と `operating_point_iterations` に回数で許容を置く（測った差の 4/3 倍、少なくとも 2 回。ほかの回数とほかの 43 件は完全一致）。数えない仕事・分けた回路の部分ごとの solves・allocations は見えない（`docs/benchmarks.md`）。本番のコードは変えない（既存の回数を読むだけ）。CI の `cargo test` は約 1.2 秒延びる。
* **core:** 分けた回路を解くスレッドの一部しか起動できないとき、プールは起動できた分のスレッドで動き、1 本も起動できなければ作られない（呼び出したスレッドだけで解く）ことを確かめる。
* **core:** metamorphic test の共通の土台（`tests/common/metamorphic.rs`、#10）。物理を変えない変換（部品の逆順と並べ替え、部品名・節点名・母線名の付け替え、dense/sparse、partitioning、スレッドの数、部分の順）と、その約束（同じビット、丸めの範囲、許容幅）を一つの枠組みで書き、約束を破った変換は変換・約束・列（新旧の名前）・行と時刻・二つの値を報告する。名前の付け替えは topology で全部が新しい名前になったことを確かめる。例 10 件（線形、PWM、ダイオード・サイリスタ、従属電源、飽和、変圧器と事故、同期機、`expression`、分けた回路）と、一意でない回路（どの変換でも E208）に当てる。丸めの範囲の許容は、各ケースで Windows と Linux で測った最大の差の 100 倍（最初の抵抗を 1e-7 だけ変えると整流器とサイリスタで落ちる）。
* **core:** h、h/2、h/4 の誤差から観測した収束次数を期待の次数と比べる共通の helper（`tests/common/convergence.rs`、#11）と、RLC、`vcvs`、変圧器と事故、同期機、飽和リアクトル、進行波線路、周波数依存線路、スイッチ（刻みの中と格子点）、PWM の降圧、制御ループの 10 件。格子点のスイッチと 1 刻み遅れの制御ループは 1 次を期待する。許容幅の根拠と測った次数はケースのコメントと `docs/numerical-method.md`。

### Build・CI

* 代表のモデルの実行時間を前のリリース（既定は直前のタグ `v*`）と交互に測り、`docs/performance.md` の 5 %／20 % の決まりに沿った判定の表を残す `scripts/benchmark.py` と、それを毎週と手動で走らせて artifact `benchmark-report` に残す `.github/workflows/benchmark.yml`（#15）。時間は hosted runner では数 % 動くので、判定は報告で、検査にはしない。手順と、基準値の更新・代表のモデルの足し方は `docs/benchmarks.md`。
* リリースの配布物を作る `.github/workflows/release.yml` と `scripts/release.py`（#14）。タグ `v*` の push（と手動）で、タグが `Cargo.toml` の版と合うかを確かめ、Linux（x86_64 glibc）・Windows（x64、C ランタイムを静的に結合）・macOS（Apple silicon）のコマンドを `cargo build --release --locked` で作り、ソースの `git archive` と合わせて、それぞれの CycloneDX 1.6 の SBOM（`cargo tree` がそのターゲットで解く crate、ライセンス、`Cargo.lock` の SHA-256。ソースは `Cargo.lock` と `fuzz/Cargo.lock` の全件）とビルドの入力（commit、rustc・cargo・Python・zlib・git の版、rustc のフラグ、runner、Linux はプログラムが要る glibc の最低版）を書き、全部の `SHA256SUMS` を作る。そのすべてと `SHA256SUMS` 自体に SLSA の provenance、各アーカイブにその SBOM の attestation を Sigstore で署名して付け、bundle（`*.sigstore.json`）もリリースに置く。ファイルはタグのリリースに、無ければ新しい draft に置く（`gh release view` が見つけられないとき以外の失敗では止まる）。リリースは `gh release create` で作らず、workflow が終わってから draft を `gh release edit vX.Y.Z --draft=false` で公開する（Zenodo の DOI はこの公開で付く）。アーカイブは commit の時刻（プログラムは `SOURCE_DATE_EPOCH` があればそれ）・固定の所有者と mode（ソースは `tar.umask` 0002）・名前の順で書き、gzip のヘッダに時刻を入れない。プログラムからビルド機のパスを除き（`--remap-path-prefix`、Windows は PDB の名前だけと `/Brepro`）、残っていれば止まる。Actions は commit の SHA で固定し、権限はジョブごとに最小（build と assemble は `contents: read`、attest は `id-token`・`attestations` の write と `contents: read`、release だけ `contents: write`）。確かめ方（`sha256sum`、`gh attestation verify`、bundle でのオフラインの検証、SBOM の読み方）と、タグの署名の選択肢（SSH・OpenPGP・gitsign）は `docs/releases.md`。タグはまだ署名せず、タグ `v*` を守る ruleset はまだ無い（リポジトリの設定）。macOS と Windows のプログラムはコード署名していない。

### Documentation

* `CONTRIBUTING.md` の CI の実行条件を今の workflow に合わせた（#17）: `ci.yml` は push と pull request で動き、手でも起動できる。何を検査するか（3 OS の fmt・clippy・テスト、Windows の feature `dll`、Rust 1.85.0、ライセンス、wasm と web、Python 3.11 と Linux の 3.10）と、定期と手動だけの `security-nightly.yml`（毎日）・`fuzz.yml`（毎週）を書いた。
* `docs/releases.md`（リリースの配布物と、その確かめ方、#14）と `docs/benchmarks.md`（仕事量の記録と実行時間の報告、#15）を足した。`docs/python.md` に高調波の位相・窓・対称分と前の `harmonics` からの移り方、`docs/numerical-method.md` に metamorphic test と収束次数の試験（#10・#11）、`docs/model.md` に E302 を書いた。

## 0.30.0 (2026-12-12)

モデル形式は `"0.21"` のまま。丸め誤差だけで解が決まる（一意でない）回路を新しい E208 で止め（#2）、構造化された出力に `format` と `format_version` を付けて結果の記録を atomic に置き（#6）、形式の版を `FormatVersion` で値として比べ、版による既定値と `migrate` を一か所にまとめる（#3）。分けた回路を解くスレッドのプールの安全の前提を型と不変条件にし（#1）、`openkeito-core` と `openkeito-test-dll` の `unsafe` の lint を強めた（#5）。**丸め誤差だけで解が決まる回路は `completed` にならず E208 で止まり、出力に 2 つの欄が加わる**（次の節）。ほかのモデルの結果は変わらない（例の CSV は v0.29.0 とバイトまで同じ）。

### 結果が変わるモデル

* **丸め誤差だけで解が決まる回路（#2）。** 抵抗のコンダクタンスとそれを帰還する従属電源の負のコンダクタンスが打ち消し合う回路（ループ利得がちょうど 1）や、解く周波数でちょうど共振する無損失の L-C は、今までは警告なしに `completed` になり、部品の順序と dense/sparse で符号まで変わる任意の値（1 ノードで 3.6e16 V など）を返していた。この版では E208 で止まる（E200 になる順序もある）。周波数スキャンのその周波数は空の行と W193 になる。乱数で作った特異な回路の 11 族（8 順序 × dense/sparse、17,600 実行）で今まで `completed` だった 3,324 実行はすべて止まり、利得を特異な値から 1e-6〜1e-12 ずらした回路 6,400 実行は今までどおりバイトまで同じ結果で完走する。例 47 件と `examples/grid_test` の機器モデル 3 件（単独では E203 のまま）の CSV・警告・要約の回数、スキャンの例 2 件の `scan.csv` は v0.29.0 とバイトまで同じ。
* **構造化された出力（#6）。** `summary.json`（run と scan）・`batch-summary.json`・`topology.json`・`validate` の出力など（CLI・Python・WebAssembly・MCP）の最上位に `format` と `format_version`（`"1"`）が加わる。既存のフィールドと CSV は変わらない。`format` の無い文書は 0.29.0 までの版が書いたもので、版 `"1"` の形。
* **Rust の API。** `SimError` に `NotUnique` と `Equations` が加わり（網羅的に `match` するコードは直す必要がある）、`openkeito_cli::failed` と `RunOutput::invalid` は `format` を引数に取る。

### Features

* **cli:** 構造化された出力にソフトウェアの版と独立な `format` と `format_version`（`"1"`）を付け、`summary.json`・`batch-summary.json`・`topology.json` などは同じディレクトリの一時ファイルに書いて sync してから名前を変えて置く（#6）。既存のフィールドは変えない。一覧と互換性の決まりは `docs/model.md` の「Output formats」。Rust の `openkeito_cli::failed` と `RunOutput::invalid` は `format` を引数に取る。
* **model:** 形式の版を一か所で扱う（#3）。`openkeito_model::version` の `FormatVersion`（`major`・`minor`、`Ord`、`parse`・`Display`、`V0_1`〜`V0_21`、`CURRENT`、`SUPPORTED`）で版を値として比べ、`"0.10"` と `"0.9"` を文字列で比べない。版によって意味が変わる決まり（`switching` の既定、`expression` の予約名、定常状態の初期化の直流部分、`priority` の信号、仮想インピーダンスの `threshold_pu`）は `VersionRule` にまとめた。読み込みは `migrate::normalize` を通り、宣言した版の既定値をモデルに書き込む（今までは `read.rs` にあった）。`migrate(model, to)` は版を上げ、意味を保つ既定値を書き込み（`"0.10"` より前のモデルには `"switching": "grid"`）、どのフィールドでも保てない変化（`"0.10"` が予約する名前を使う `expression`、`"0.16"` が始めに解く直流部分、`"0.16"` からはブロックの名前とも読める固定の `priority`）は断る。将来の `openkeito migrate` の土台。`"0.1"`〜`"0.21"` の 21 版それぞれのモデルを `crates/openkeito-model/tests/data/compat/` に置き、どれもそのまま読め、一つ前の版では E102 になり、`migrate` で `"0.21"` にしたモデルの結果ファイルが元とバイトまで同じことをテストする。`openkeito-core` は版の文字列を見ない。JSON の表現、JSON Schema、診断と結果は変わらず、`VERSION`・`SUPPORTED_VERSIONS`・`version_at_least` などの公開 API はそのまま残す。
* **py:** `openkeito._native.format_version()` と `supported_format_versions()`。パッケージの版の比較は `openkeito._version` 一つにまとめた（`convert.version_rank` はそれを指す）。
* **wasm:** `formatVersion()` と `supportedFormatVersions()`。web のテストは `New` の版をこれと比べる。
* **core:** 丸め誤差だけで解が決まる（一意でない）連立方程式を新しい E208 で止める（#2）。分解に成功した行列ごとに、ピボット |u_kk| を、その行に要素が書き込んだ値の最大で割った p を見る（dense は書き込みを受ける `Stamp` で行ごとの最大を記録し、行列の値と加算順は変えない。sparse は三つ組から読む）。p がどれも 1e-6 以上なら一意（通常はここで終わる）。そうでなければ、p が 1e-6 未満のピボットを含む連結成分について、要素が書いた値の絶対値の和 E に対する Skeel の成分条件数 ‖|A⁻¹|E1‖∞ を Higham の 1 ノルム推定（A と Aᵀ の求解。dense の LU に転置の前進・後退代入を足し、sparse は faer の `solve_transpose_in_place_with_conj`）で見積もる。推定は下界なので、1/(8ε) ≈ 5.6e14 の 1/10 以下のときだけ一意とする。超えれば Bauer の成分条件数 ρ(|A⁻¹|E) を成分ごとに冪乗法（Collatz–Wielandt の上下界で打ち切り）で求め、5.6e14 を超えるか NaN なら E208（ρ がそれを超えると、各成分を E の約 47nε 倍以内で動かした中に特異な行列がある。Rump 1999）。検査するのは刻みの行列（分割した部分、動作点の再分解を含む）、`t = 0+` の 2 次解の行列（落ちたら節点方程式の解へ黙って戻らない。既定の ε で 2 次解の行列が特異なときも、拡大中と同じく ε を広げる（W222）。`t = 0+` でだけ C/ε を打ち消す `vccs` で、今までは行 0 が 1e16〜1e32 V のまま完走していた）、直流の定常状態（従属電源の出力を通るインダクタのループで、その出力を外して解き直す経路を含む）とフェーザの定常状態。`t = 0+` の節点方程式の行列と、t = 0 でダイオードの状態を決める試しの分解は検査しない（C/ε と ε/L が並び、正常な回路でも ρ が大きい）。刻みの行列は `t = 0+` のあと、最初の行を書く前に分解・検査する（分解の回数は変わらない）。E208 のメッセージはどの解か（`the solution at t = ...`、`the dc solution of the steady state`、`the steady-state (phasor) solution at 50 Hz`）、未知数と成分条件数を書き、hint は打ち消し合う部品の名前（打ち消す要素がなければその未知数の式に書く部品）と直し方を書く。回避のオプションは設けない。1 つの P コアで変更前と交互に 9 回走らせた最良で、例と輪の実行時間の変化は +0.1〜+4.8 %（`two_level_bridge` +0.1 %、`buck_interpolated` +1.9 %、最大は `three_phase_fault` の解の時間。検査が足す仕事は分解 1 回あたり約 40 ns。輪の解の時間の差はコードの配置によるもので、両方を codegen-units 1 で作ると +0.3〜+1.1 %。`docs/performance.md`）。Rust の `SimError` に `NotUnique` と `Equations` を足した（`SimError` を網羅的に `match` するコードは直す必要がある）。

### Bug Fixes

* **core:** 周波数スキャンで、解く周波数でちょうど共振する無損失の L-C の行は、丸め誤差だけで決まる巨大なインピーダンスを書いていた（#2）。その周波数は特異な周波数と同じく空の行にし、W193 の文面に理由を足した。
* **py:** `transition.add_machine_controls` が、機械の制御を足したモデルの版を `"0.5"` に下げていた（`"0.5"` より新しい版のモデルでも）。上げるだけにした。
* **cli:** `openkeito batch --force`（Python の `run_batch` も）で、今回は無効で走らなかった case のディレクトリに、前の batch の結果（`completed` の `summary.json` など）と `model.json` が残っていた（#6）。消すようにした。case の入力がそのファイル自身のときは残す。
* **core:** 分けた回路の部分を解くスレッドのプールで、タスクが panic すると、元の panic の中身を捨てて「a part of the circuit panicked while it was solved」で panic し直していた（#1）。最初に panic したタスクの中身（payload）を残し、呼び出しのタスクがすべて終わってから `resume_unwind` でそのまま投げ直す。

### Code Refactoring

* **core:** スレッドプール（`sim/pool.rs`）の安全の前提を型と不変条件にした（#1）。`run`・`run_on`・`run_fixed` は `&mut self` を取り、同じプールへの同時の呼び出しとタスクの中からの呼び出しは借用の検査でコンパイルできない。タスクの数は `MAX_TASKS`（64 bit で `u32::MAX`、`isize::MAX` 以下）までと assert し、`run_fixed` の呼び出しの番号は 2^32 で回ることを明示した。呼び出しは共有の `job` を必ず null に戻し（呼び出したスレッドが巻き戻るときもガードが待ってから戻す）、始めと終わりの不変条件（`job` が null、`pending` が 0 など）を `debug_assert!` で確かめる。`SeqCst` は変えず、正常の経路で増えたのは `job` を null に戻す store 1 回だけ（panic を見る `swap` は `load` になった）。8 つの P コアに固定し、スレッド数を 8・4・2 に固定した 7 回の中央値（µs/刻み、変更前 → 変更後）で、1000 母線の輪 `auto` 81.75 → 80.71（8 スレッド）、インバータ 8 台 20 µs `every_line` 27.10 → 27.40、IEEE 39 母線 `every_line` 22.82 → 22.94、`line_areas` 2.93 → 2.75（2 スレッド）。比は 0.94〜1.02 で、ばらつきの大きいインバータ 8 台 10 µs `grid` の 8 スレッド（どちらも 1 回ごとに 13〜37 µs）を除く。`result.csv`・`events.csv` はバイトまで同じ。
* **core:** `openkeito-core` と `openkeito-test-dll` の `unsafe` の lint を強めた（#5）。`unsafe_op_in_unsafe_fn` と `clippy::undocumented_unsafe_blocks` を `deny` にし、`unsafe fn` の中の unsafe な操作（DLL の文字列とバッファの読み書き、線路の端の型の付け替え、テスト用 DLL の `Model_*`）をそれぞれ小さい `unsafe` ブロックに分けて、すべての `unsafe` ブロックと `unsafe impl` に何が健全さを保つかを `// SAFETY:` で書いた。夜間の Miri はプールのテストに加えて線路の端を分ける `LineEnd::into_view` のテストも走らせる。

### Documentation

* 新しい形式の版を足す手順（`supported_versions!`、`VERSION_ADDITIONS`・`since()`、`VersionRule` と `migrate`、互換の fixture、web・README・wasm README の版、CHANGELOG）を `AGENTS.md` と `CONTRIBUTING.md` に書いた（#3）。`docs/model.md` に「Output formats」（#6）と、書き出した JSON を読み直すと桁の多い数が 1 ulp ずれうることを書いた。`docs/numerical-method.md` と `docs/performance.md` に E208 の検査とその計算時間を書いた（#2）。

## 0.29.0 (2026-12-11)

モデル形式を `"0.21"` に上げた（`simulation.threads` の `"auto"`。`"0.20"` までのモデルはそのまま読む）。線路で分けた回路の動作のある刻みもスレッドで部分ごとに並列に解き（#51）、PEM のセルの Tafel の係数と手引き 2、MCP の実行系の tool の resource budget、読み込みの fuzz を足し、台形則の始まりと読み込みの不具合を直す。**線路で分けた回路の一部の結果と、要約の `solver.threads` の意味が v0.28.0 と変わる**（次の節）。

### 結果が変わるモデル

* **線路で分けた回路の一部（#222）。** v0.28.0 では、部分を解く順（`components` の並べ替え）で結果が変わることがあった。この版では部分の端が相手の端を刻みの始めの値で読むので、結果は部分の順とスレッドの数によらず、そうした回路の値は v0.28.0 と変わる。インバータの輪をもとにしたランダムな分けた回路 333 個では 60 個が変わり、差は列の最大値の 64 % まで（Features の 1 つ目）。v0.28.0 の例 47 件と `examples/grid_test` の機器モデル 3 件の CSV と `validate` の出力は、バイトまで同じ。
* **要約の `solver.threads`。** 今までは使ったスレッドの数だったが、この版では刻みを解いた最も多いスレッドの数になる。走りながら測って決めるので、同じモデルでも機械と走らせるたびに違いうる（行・事象・回数は変わらない）。例では `line_areas.json` が 1 → 2。刻みを 1 つも解かずに止まった実行では 0（今までは 1。例では単独で E203 になる `examples/grid_test` の機器モデル 3 件）。要約の `simulation.threads` は与えたとおり（数か `"auto"`）。
* **台形則で、`zero_state` の部品があるか W222 の始まりの回路（#195）。** t = 0 の次の刻みが後退オイラーの半刻み 2 つになり、そのあとの行も変わる。例を台形則に変えて比べると、変わるのは `partial_initialization.json` だけ。
* **MCP の実行系の tool（#7）。** 既定の resource budget を超える呼び出しは断られる（`--no-budget` で外す）。MCP の `estimated_wall_s` は今までより小さい。CLI と Python の API は変わらない。

### Features

* **core:** 線路で分けた回路で部分が自分の動作をとる刻み（`interpolated` の分けた刻み、格子点の動作）も、`simulation.threads` が 2 以上ならスレッドで部分ごとに並列に解く（#51）。線路の 2 つの端は刻みごとに別の物になり、相手の端を刻みの始めの写しで読む。行・事象・回数はスレッド数と部分の順によらずバイト一致する。部分の端が数える相手の端の動作の数と、相手の端が刻みの中で直した前の刻みの値は、刻みの始めのものを読む（今までは部分の順によって刻みの中の値を読むことがあった。例 47 件と測った 8 ケースの結果は変わらない。インバータの輪をもとにしたランダムな分けた回路 333 個では 60 個が v0.28.0 と違う。そのうち 49 個は v0.28.0 自身が部分の順で変わる回路で、差は列の最大値の 64 % まで。残り 11 個は `grid` の回路で、格子点の動作で変わった相手の端を v0.28.0 は刻みの中で読んだ。差は 9.9 % までで、分けない回路との差は v0.28.0 と同じ大きさ（14〜57 %）。）。制御ブロックは `Sync` になった（DLL のブロックは `&self` で DLL を呼ばない）。
* **model:** `simulation.threads` に `"auto"`（機械のスレッドの数まで、形式 `"0.21"`）と `openkeito run --threads auto`（#51）。形式の版を `"0.21"` に上げた（`"0.20"` までのモデルはそのまま読む。`"auto"` を `"0.20"` 以前で使うと E102）。web の `New` も `"0.21"`。要約の `simulation.threads` は与えたとおり（`"auto"` か数）。
* **core:** 分けた回路の刻みを何本のスレッドで解くかを、走りながら測って決める（#51）。候補はプールのスレッド数から半分ずつ 2 まで、と 1。最初の 64 刻みのあと、1 スレッド、次に多いスレッドから下る順に候補ごとに 64 刻みを続けて解き（初めの 8 刻みと遅い 1/8 は数えない。最良の 1.25 倍より遅い候補で下るのをやめる）、多いスレッドは少ない方の最良より 10 % 以上速いときだけ選び、16384 刻みごとに測り直す。変数 `OPENKEITO_EXACT_THREADS` を立てると、与えたスレッドの数をそのまま使う（スレッドの数ごとの時間を測るため。`paper/figures/performance.py` の測定はこれを使う）。プールの大きさは `threads`・コア・部分の数まで（今までは動作のない刻みの仕事で決めたので、インバータ 8 台に 8 を頼んでも 2 だった）。動作のない刻みは今までどおり仕事の目安（`THREAD_WORK`）のスレッド数だけを使い、使わないスレッドはすぐ眠る。`solver.threads` は刻みを解いた最も多いスレッドの数になった（測った結果によるので、同じモデルでも走らせるたびに違いうる。行・事象・回数は変わらない。例 47 件では `line_areas` が 1 → 2）。
* **mcp:** 実行系の tool に共通の resource budget を入れた（#7）。`openkeito.mcp_server.Budget`（モデルの大きさ 10 MiB、部品と制御 5 000、刻み 10 000 000、結果の行 1 000 000、結果の推定バイト 512 MiB、ケース 100、推定の計算時間 120 s）を超える呼び出しは、出力を作る・変える前に tool error で断る。`--max-...`（環境変数 `OPENKEITO_MCP_MAX_...`）で個別に変え、`--no-budget`（引数のみ）で全部外す。**今まで通っていた大きい呼び出しは断られる。** `run_transitions` の `max_wall_s` はサーバーの上限を超えられず、`estimate_only` の応答に `budget` が付く。計算時間の推定はモデルを組む時間を刻み数で伸ばさない形にしたので、MCP の `estimated_wall_s` は今までより小さい（Python の `transition.estimate` は変えていない）。CLI と Python の API に制限は無い。
* **py:** `openkeito.electrolyzer.tafel_coefficients`（#80）。PEM のセルの論文の形（陽極・陰極の交換電流密度と電荷移動係数の Tafel の 2 項と面積抵抗）を、1 つの温度で `electrolyzer_stack` の係数にする。2 項は α が違っても 1 つの対数に正確にまとまり（s = ln10·RT/(nF)·(1/α_a + 1/α_c)、t = 1/i0,eff）、部品との差は log の中の「+1」の s·log10(1 + i0,eff/j) だけ。係数はすべて定数で、その温度だけで使える（温度を変えるなら関数を呼び直す）。形式は変えない。

### Performance Improvements

* **core:** 部分が自分の動作をとる刻みをスレッドで解く形を速くした（#51）。どの部分も静かになりえない刻みは、部分ごとに格子点と刻みの残りを 1 つの仕事にして 1 回で渡す（終わりの制御信号の先読みは前に求める。格子点で失敗した部分があれば、ほかの部分が格子点のあとにしたことは数えない）。部分は仕事で釣り合う組に分け、組をいつも同じスレッドで解く。部分ごとに書く置き場を 128 バイトの境に置き、刻みの終わりの電圧・電流の最大は部分ごとに求める。Core Ultra 9 285K の P コア 8、8 スレッドで、インバータ 8 台 20 µs は 55.6 → 27.2 µs/刻み（スレッドで解く前の形は 32.5）、1000 母線の輪 `auto` は 306.5 → 81.5 µs（同 98.8、全 24 コアの 24 スレッドで 71.4）。機械によって違い、Ryzen 9 9900X の WSL（2 つの CCD にまたがる 8 物理コア）では 1 スレッドのインバータ 0.53 倍、輪 0.355 倍だった。8 スレッドでの部分の仕事の合計の膨らみは +43 % → +30〜35 %（インバータ）、+56 % → +17〜23 %（輪）。

### Bug Fixes

* **core:** 線路で分けた回路の結果が、部分を解く順（`components` の並べ替え）で変わることがあった（#222、v0.28.0）。部分の端は相手の端を刻みの始めの値で読むようになり、結果は順・スレッド数によらない。そのため、分けた回路の一部で結果が v0.28.0 と変わる（インバータの輪をもとにしたランダムな分けた回路 333 個のうち 60 個。差は上の Features の項目のとおり）。
* **core:** 台形則で、`zero_state` の部品があるとき、または t = 0+ を広げた区間で解いたとき（W222）は、t = 0 の次の刻みを後退オイラーの半刻み 2 つにする（#195）。
  * そうした始まりは解とそろわない。刻みより十分速いモードや、回路が代数的に決める量（理想電圧に並ぶ C の電流など）が、解でない値から動き出す。台形則はその誤差を毎行の正負の入れ替わりのまま残していた。
  * #181 の回路（20 kV の母線に −30 Mvar の `zero_state` の負荷、L/R = 3e-7 s の並列の R-L、50 µs）では、負荷の電流が 4649 A に対して 3812 A ずれていた（8132、259、7656、168 A と振れる）。今は 1 A。
  * その刻みは 1 次になる。代数的な電流には、h/4 × t = 0 の微分の小さな交番が残る（50 Hz の電源にじかに並ぶ C で ωh/4、50 µs で 3.9e-3）。
  * #156 の飛びのある始まりと、ほかの始まりは、今までとビットまで同じ。
  * W222 の回路では、始まりの誤差は消える（#194 の回路で 1.9e6 A → 2.8 A、2S-DIRK は 10.6 A まで）。ただし `vcvs` の制御が自分の出力の節点を読むと、そのあとも誤差は刻みごとに増える（#212、docs の限界）。始まりがほぼ合っていた回路では、半刻みがこの増える交番を始めることがある（乱数回路 132 個のうち 11 個で、0.1 s 後に列の最大値の 1〜143 倍）。W222 の台形則の注記は 2s-dirk を勧める文にした。
  * 2S-DIRK は変わらない。
  * 例 47 件と `examples/grid_test` の 6 件（JSON 53 個）の出力は、v0.28.0 とバイトまで同じ。どれも台形則を使わない。
  * 全例を台形則にして比べると、変わるのは `partial_initialization.json` だけ。
* **model:** フィールドを順に並べた最上位の配列（`["openkeito-model","0.1",…]`）を読むと panic していた（#4）。E001 にする。
* **model:** batch と schedule の E001 の `column` を、unknown field / variant でも model と同じ UTF-8 のバイトの列にする（#4。今まではこの 2 つだけ文字数）。空の文書と改行の直後で終わる文書の `column 0` は 1 にする。BOM のある文章で、ブラウザ版が 1 行目の位置を 1 文字ずれて選ばないようにする。
* **model:** 長いキーの下にたくさんの値がある文書で、読み込みが数百 MB を使っていた（#4）。重複キーの診断は 100 件まで。

### Tests

* **model:** 読み込み・式のパーサ・書き出して読み直すことの cargo-fuzz のターゲット 4 本（`fuzz/`）と、見つけた入力を `cargo test` で回す回帰試験、週 1 回の CI（`.github/workflows/fuzz.yml`）（#4）。
* **core:** 電解槽の試験に PEM の係数の組（Pfennig ほか 2025 の 60 °C のセル、25 セル・0.6 m²）を 3 組目として足し（#80）、定電圧での電流（0.01〜3 A/cm²、2.9e-11 以内）、電流の段の応答（3.2e-14、9.93 ms）、抵抗・表・コンデンサ・電源での組み方との比べ（6.2e-8）を、アルカリ形と PEM 形の両方で回す。
* **core:** インバータの輪をもとにしたランダムな分けた回路 480 個で、行・事象・回数が部分の順・スレッドの数・スレッドの数を測るかどうかによらずビットまで同じことを確かめる試験（`tests/random_parts.rs`）と、動作のある刻みを部分ごとに並列に解いた時間とビット一致を測る benchmark（#51）。

### Documentation

* 手引き 2「10 MW の水電解、アルカリ形と PEM 形」（`docs/tutorial/02-electrolyzer-plant.md`、スクリプト・図 3 枚・数字の試験）: 公開の PEM のセルの当て直し（論文の運転点と −0.64 mV）、10 MW・1200 V での 2 つのスタックの規模、6.6 kV の系統と定格の確かめ、10 → 6 MW の段（直流電圧はアルカリ形 −10.2 %、PEM 形 −6.2 %、変調率）、二重層の C の 2 値（2 F/m² と 22 356 F/m²）の比べ。model.md に Tafel の形からの当て直しと C の値の幅を書く。

### Build・CI

* CI に Rust 1.85.0（`rust-version`）と `Cargo.lock` のままで `cargo test` を走らせるジョブを足し、Action をコミットに固定した（dependabot が週ごとに更新を提案する）（#5）。毎日の検査（`.github/workflows/security-nightly.yml`）は、依存の advisory（間接依存の unmaintained・unsound も）、Python の依存の既知の脆弱性、スレッドの試験の Miri と ThreadSanitizer を走らせ、絞り込みに合う試験が無いと失敗する。`[workspace.lints]` を全 crate が引き継ぎ、unsafe の要らない crate は `forbid(unsafe_code)`。
* advisory と yanked の出る依存を patch 版に上げた（serde 1.0.230、serde_json 1.0.157、pin-project-lite 0.2.19 ほか）。

## 0.28.0 (2026-12-11)

モデル形式は 0.20 のまま。OpenDSS の回路からの変換、変換器の運転点と水電解のスタックの規模の関数、使い始めの手引き、ブラウザ版の画面の並びと開く・保存を足し、定常の初期化と t = 0+ と W220 の不具合を直す。v0.27.0 の例 47 件と `examples/grid_test` の機器モデル 3 件の CSV と `validate` の出力は、この版でも v0.27.0 とバイトまで同じ。スイッチが t = 0 に動く回路では `validate` が変わりうる（偽の W187 が消える、t = 0 に開く遮断器で W187 が出る、`zero_state` の C で W188 が出る）。

### Features

* **web:** モデルを開く（`Open…`、編集欄へ落とす）・保存する（`Save model`）・小さなモデルから始める（`New`、形式 `"0.20"`）。例の編集はブラウザの中（`localStorage`、送らない）に残り、再読み込みや例の切り替えで消えない（例は `(edited)` の印、`Forget them` で消す）。自分のモデルは一覧の `Your model` と `#own` に 1 つ残る。
* **web:** 診断の件数を `Run` の横に出す（押すと一覧へ）。JSON が読めない間は、最後に描けた図を薄くして残す。
* **web:** フォームの `+ Component` は、モデルがまだ使っていないノードと母線で部品を足す（今までは例の `n1`・`n2` のまま、既存の回路に黙ってつながった）。
* **web:** 画面の並びを変える。上の帯（例・開く・保存・`Run`・診断の件数・状態、スクロールしても見える）、左にモデル（`JSON`・`Form`・`Diagnostics` のタブ）、右に図とその下の結果のタブ（`Waveforms` ほか）。左右と上下の境目は引くかキーで動かせ、位置はブラウザに残る。図は結果のタブから外れ、「Show the waveforms below the diagram」の切り替えは要らなくなった。図の上の操作は 1 行（配置のファイルは `Layout` の中、説明は `?`）、時刻の帯は図の下、図は既定で右の高さの 66 %。幅 1200 px より狭いと縦に並ぶ。図の名前の字（Run の後、中央値）は 1440 × 900 の `three_phase_fault` で 18 → 21 px、1024 × 768 で 21 px のまま。
* **web:** `build.mjs` は binaryen の `wasm-opt` があれば `-O3` をかける（0.27.0 で 6.77 MB → 5.11 MB、gzip 1.70 MB → 1.58 MB）。`--no-wasm-opt` で止める。出力はいったん手元の一時ディレクトリに書いてから置き換え、読み直して確かめる（ネットワークドライブへその場で書くと切れた）。
* **py:** `openkeito.opendss.from_opendss`（#125）。OpenDSS の回路を DSS-Python（extra `opendss`）で解き、その潮流から始まるモデルにする（形式 0.14、節点ごと、3・2・1 相）。電源は Yprim の 3×3 のインピーダンスの後ろの `three_phase_source`、線路は導体の数の `pi_line`（容量なしは `coupled_rl`、開閉器は抵抗）、2 巻線の変圧器と電圧調整器は相ごとの単相 `transformer`（Δ は高圧側が k と k−1、低圧側が k と k+1、Euro は逆、Δ–Δ は両方 k と k+1。潮流のタップを定格電圧に）、励磁と浮きの防ぎは Yprim の差を測って枝に、Rneut・Xneut は中性点から大地へ、負荷は枝ごとの定アドミタンス（負の電力は電流源）、コンデンサと並列の Reactor は Yprim の枝、直列の Reactor は `coupled_rl`、発電機・PV・蓄電池・Isource・WindGen は潮流の電流の電流源。制御は運転点のまま、保護は落とし、どちらも警告に名前を出す。表せない要素（故障、単巻変圧器、単相の Vsource、4 巻線以上の変圧器など）は黙って落とさず `ConversionError`。母線 `650` の節点 k は `650.a/.b/.c`（k ≥ 4 は `650.n<k>`）、大地に道の無い節点は 100 MΩ で大地へ（警告。この抵抗は潮流に無い 3V²/R の負荷で、34.5 kV の島の外を 1.5e-7 pu 動かす）。潮流で電圧の無い負荷の枝（上流で開いた相）は定格の定インピーダンスにして警告に出す。Xneut が負の中性点は `ConversionError`。
* **py:** `from_opendss` の 3 巻線の変圧器（#125）。相ごとに、内部の節点 `<名前>_star<k>`（1 kV）のまわりの単相 2 巻線 3 台の星形にする（3 相、または単相 3 線の中性点付きの変圧器）。脚 i は巻線 i の %R と星形の等価のリアクタンス（X_H = (XHL + XHT − XLT)/2 など）、巻線 1 の kVA が基準。星形の枝のリアクタンスが正でなければ `ConversionError`。Δ 巻線の向きは、エンジンと同じく巻線 1・2 だけで決める: 片方だけが Δ なら、2 つのうち電圧の高い方（同じなら巻線 1）が Δ のときすべての Δ が k と k−1、Y のとき k と k+1、Euro は逆。両方 Y か両方 Δ なら k と k+1（Euro でも）。2 巻線の結果は変わらない（Δ–Δ は相対の位相が同じ）。収束しないときの案内に `Set MaxIterations=100` を足した。
* **py:** `openkeito.power_flow`: 母線から見た系統のテブナンの等価（`thevenin`。モデルそのものの位相の解を、母線に理想の電源を置いて 2 回解く）と、その後ろの変換器の運転点（`converter_operating_point`。2 母線の潮流を閉じた式で解き、`operating_point` に書く電圧・位相を返す。`dc_power_mw` ではリアクトルの損失を足し、直流側がちょうどその電力を取る）。`examples/electrolyzer.json` で等価は電源と変圧器の閉じた式と 2e-8 以内、運転点は位相の解の母線電圧と 1e-9・角 1e-8° 以内、`dc_power_mw=-1.5` でスタックは t = 0 に 1.5 MW を 1e-8 以内で取る。
* **py:** `openkeito.electrolyzer.size_stack`（電力・電流密度・セル数または直流電圧から面積）、`stack_at_power`（電力での電流・電圧・電流密度・セル電圧・水素 kg/h・kWh/kg）、`hydrogen_kg_per_h` と `HYDROGEN_KG_PER_MOL`。

### Bug Fixes

* **core:** 定常の初期化で、コンデンサと開いたスイッチだけが残りとつなぐ部分（開いた遮断器の先のフィルタなど）を E206 にせず、境をまたぐコンデンサの電荷が 0 の電圧から始める（#145）。静止から電源が立ち上がるときに着く所で、インダクタのループの鎖交磁束 0 の双対。遮断器・L・C は 0 V、C・L・遮断器は母線の 1000 V、母線に 1e-4 F・大地に 3e-4 F の間に L か R がある分圧は 250 V で、6 形 × 12 の並び × 密・疎の 144 回が 1e-6 V 以内で警告なし。C だけが触れる節点（C 2 つの直列の間）は今までどおり 0 V で、分圧にならない（docs の限界）。直流の電流が入るときは今までどおり E206（電流と節点の名を出す）。
* **core:** `vcvs`・`ccvs` の出力を通るインダクタのループを、鎖交磁束 0 で解く（#144）。今までは行列が特異で、#144 の回路では密の LU で 40 の並びのうち 21 が警告なしに −10 A から始まり、19 と疎の 40 が E206 だった。今は 80 回とも 0 A（7.3e-22 以内）で警告なし。鎖交磁束 0 で出力に電圧が残るときは、センス端子がループの電流を決めているので、その出力を外して今までの式で解き直す（#144 の vcvs を ccvs にした回路は −10 A、今まで解けていたランダムな回路 53 個は今までと同じ値。どちらも試験にした）。それでも解けないとき（出力がループを直流の電圧に保ち、電流が限りなく育つ）は、インダクタと電源の名を出して E206。
* **core:** 従属電源が正弦波を運ぶダイオードの E206 の文が、導通しているダイオード（相の解は阻止として解くので運べない）と、正弦波が周期内で導通させる阻止のダイオードとを言い分ける（#150）。
* **core:** 線路で分けた回路で部分が自分の動作をとるとき、1 つの瞬時の中で閉じてまた開くダイオードの 2 つの事象（何も変わっていない）を、全体で解くときと同じに消す（#51）。格子点で閉じ、刻みの始めに取った瞬時でまた開く場合に、番号の若い部分が同じ刻みの中に別の時刻の事象を持つと、今までは 2 つとも残った（部分の順で事象が変わった）。行は変わらない。
* **web:** 約 4 MB（10 万行）より大きいモデルで、行番号を作る所でスタックが溢れ、開く・貼り付けが途中で止まった（前から）。子を少しずつ足す。20 MB（15 万部品）も開き、検証し、走る。
* **web:** 図の `Circuit (n)` のボタンの文字が地と同じ色で見えなかった（CSS の優先度。v0.10 から）。
* **core:** 直流の部分の W220 の分母の下限（インダクタの最大の電流 × 最小の抵抗の 1e-3）を、自分の電圧がある集まりには使わない（#155）。電圧がコンデンサでつながる集まりの最大の 1e-3 を超え、丸め（全体の最大の直流電圧、電流 × 最小の抵抗、インダクタの L·i/h の最大の 1e-9）より上なら、その電圧と比べる。400 V・0.1 mH × 2・0.1 mF・電流源の負荷 2 kA で、コンデンサを外して極が 0〜800 V に振れる回路は、放電抵抗 1 MΩ で W220 なし（比 1e-4）→ W220（比 0.5）。100 MΩ まで W220 が出て、200 MΩ からは出ない（docs の限界）。
* **core:** 従属電源が駆動する集まりの W220 の分母を、自分の電圧（利得 × 実際に読む量）と、利得 × 読む側の丸めの大きさの 1e-5 の大きいほうにする（#147）。読む側の丸めの大きさは、電圧なら読む節点とコンデンサでつながる集まりの最大の電圧、電流ならセンスの集まりとコンデンサでつながる集まりのインダクタの最大の電流。出力が電流なら集まりの節点の最大のコンダクタンスで電圧にする。従属電源の鎖もたどる。1500 V の母線のコンデンサの電流を読む `ccvs` 0.1 Ω・`cccs` 1e-3、1 µF・10 kΩ の高域を読む `vcvs` で、出力が正しい（ずれ 5e-9〜1.5e-7 V）のに出ていた W220 が、刻み 3 通り × 2 方式のすべてで消えた（比 1.1e-3〜98 → 5e-5 以下）。外した 1 mF を 10 mV に充電して `cccs` の出力につなぐと W220 は出る。500 kV の線路の 0.1 Ω の 10 V を読む `vcvs`・`vccs`、2 kA の横の 10 mA を読む `ccvs`・`cccs` の出力（約 10 V）を 0.3 % ずらすと、4 種とも W220 が出る（`vcvs`・`vccs` は main と同じ比、`ccvs`・`cccs` は main の半分の比 1.3e-3〜1.5e-3）。小さい量を大きい量の横で読む電源は、利得 × 大きい量の 1e-8 まで W220 なしにずれうる（1 kΩ の `ccvs` で 0.02 V、0.2 %。docs の限界）。
* **model:** W187 は、スイッチを t = 0+ の状態（t = 0 の動作の後）で見る（#179）。今までは `initially_closed` だけを見ていたので、`close_time_s` 0 や定数 1 の `command` で t = 0 に閉じる遮断器の先に C があっても偽の W187 が出て（母線は 8.28・8.58 倍で有限）、`open_time_s` 0（`open_at_current_zero` false）や定数 0 の `command` で t = 0 に開く遮断器では W187 が出なかった（母線は 50 µs で 1.1e7 倍、10 µs で 5.7e7 倍）。電流零を待つ開きは開いたものとみなす（`zero_state` の電流の段がスイッチの電流を回すので、#179 の回路では電流が零に近い 1 相が t = 0 に開き、43・217 倍）。電圧零を待つ閉じは閉じていないものとみなす。ほかのブロックが出す `command` は今までどおり `initially_closed`。
* **model:** 新しい警告 W188（#181）。`zero_state` のキャパシタンス（`capacitor`、`controlled_capacitor`、無効電力が負の `three_phase_load`・`voltage_dependent_load`）の両端を、`zero_state` でないキャパシタンス・理想の電圧源・抵抗の無い閉じたスイッチだけでつなげるとき、t = 0 の電圧の段で電荷が一度に動く。2S-DIRK の t = 0 の行（1e-6 刻みの区間で解く）はそれを 1/刻みで育つ電流で見せる: 20 kV の母線の −30 Mvar の負荷と 0.1 µF で 3.9e7 A（50 µs）・1.9e8 A（10 µs）、0.1 µF なしで 7.8e2 A。台形則は t = 0+ の 2 つの小さい刻みの 1 つ目で段を受け、t = 0 の行は 7.8e2 A なので、W188 は 2S-DIRK だけで出す。
* **core:** 中性点が gnd でない節点の `voltage_dependent_load` の定電力が、定常の解で収まらなかった（E207、#154）。行列には (n/2)Y だけを入れていたので、定電力（n = 0）では中性点の電位が中性点の抵抗だけで決まっていた（6.6 kV・1 MW・電源 4 mH で 84 Ω から上）。中性点が節点の負荷は、行列に少なくとも Y/2 を入れる。中性点 1 Ω・1 kΩ・1 MΩ、Q ±0.3 Mvar で収まり、閉じた式と 1e-10 以内。中性点が gnd の負荷は今までどおりで、例 47 件と `examples/grid_test` の 6 件（JSON 53 個）の CSV・警告・事象は直す前とバイトまで同じ。不平衡の母線で中性点の抵抗が大きい（同じ負荷で 3 kΩ から上）定電力・定電流は、不平衡の大きさによって今も E207 で止まる（a 相から大地に 50 Ω〜5 kΩ では 3 kΩ〜1 MΩ のすべてで E207、50 kΩ では一部だけ。docs の限界）。
* **model:** 必須の欄の名前の打ち違いは E001 が 1 件になる（今までは「unknown field」と、同じ欄の「missing field」の 2 件）。unknown field の hint が名前を挙げる欄（`Write "resistance_ohm" in place of "resistance"`）が無いことは、もう言わない。部品・制御・出力・`frequency_scan` の中（入れ子の物も）、`simulation`、モデルの一番上で同じ。似た欄の無い未知の欄（`"zzz"`）なら、今までどおり 2 件。`validate`・`run`・`topology` の出力（CLI、Python、MCP、wasm）で件数が減る。誤りの無いモデルと、ほかの誤りは変わらない。
* **core:** 台形則で、大きな直流リンクの極と接地の間の小さいコンデンサ（1〜100 nF）の電圧が、定常から始めた最初の刻みで警告なしに跳んだ（#157）。t = 0+ で 2 つ目の解に差し替える条件に「コンデンサの電流の差が、通常の刻みでそのコンデンサの電圧を、集まりの最大の電圧の 1e-7 より動かす」を足した。400 V・10 mF・5 kA・1 nF・接地 1 MΩ・刻み 50 µs で、0 V の極が −2.7 V → 1.9e-6 V。リンクの 2,160 通りで、電源の電圧の 1e-3 を超えるものが 74 → 0。
* **core:** 台形則の `"initialization": "none"` で初期値が電源と食い違うと、t = 0 の跳びを吸収した状態の丸めが、1 刻みごとに符号を変えて警告なしに続いた（#156）。t = 0+ の 2 段の解が、コンデンサの電流がその段で動かす電圧で集まりの最大の電圧の 1e-3、または節点の電圧で最大の電圧そのものより違う部分は、1 段目を 2 つ目の解で解き直す。1 kV と正弦の電源の間の 1.7 mF の電流は 420.1 A（−40 kA と +41 kA の行き来だった）、電流源と直列の 0 A のインダクタの横の電圧は −1.26 V（±2348 V だった）で、60 桁で解いた離散式と 3e-6 以内。跳びの無い始まり（定常、電源に合う初期値）は今までどおり。
* **core:** `vcvs` の出力と並列のコンデンサの、t = 0 の行の電流（#146）。t = 0+ の区間を広げる（W222）とき、2 つ目の解の行列が特異ならさらに広げる（最も広い区間では今までどおり節点の解）。issue の回路で、dense の部品の順 24 通り中 10 通りの 1334 A（台形則では 807 A）が 0 A に。台形則では、このコンデンサの電流が正弦のある回路で桁で誤ったまま続くことは変わらず、広げた区間でそうした乱数の回路 232 個中 46 個の W220 が出なくなる（W222 は出る。#194、model に限界として書いた）。

### Code Refactoring

* **core:** 線路で分けた回路で部分ごとに解く刻みを、部分ごとの文脈と、刻みの間は読むだけの共有の値で書き直し、部分を解く順を変えられるようにした（並列化の下準備、#51。まだ 1 スレッド）。部分を逆の順と乱順で解いても行・事象・回数が同じことを試験で確かめる。1 スレッドの時間は書き直す前の 0.98〜1.01 倍（`line_areas.json` だけ 1.04 倍）。

### Documentation

* **docs:** 使い始めの手引き `docs/tutorial/`（英語）。T0「入れ方と最初の 1 本」（`rlc.json`、閉じた式と 3.0e-5 V 以内）と T1「整流器の後ろの水電解」（例を走らせて要約を読む、スタックの規模、`power_flow` で整流器の運転点、`power_to_voltage_table` で電力の指令 1.5 → 1.0 MW）。各本に図を作る `.py` と図 4 枚、本文の数字を `python/tests/test_tutorial.py` が守る。README・python.md・AGENTS・CONTRIBUTING から手引きへ。`power_to_voltage_table` の電力はスタックの電力で、整流器の交流端の電力ではない（1.5 MW で 5.7 kW の差）ことを python.md に書いた。CI の pyflakes に `docs/tutorial` を足した。
* **docs:** `frequency_dependent_line` の直流の抵抗が真値とずれる限界と避け方（#160）。`fit_line` は 0 Hz を持たないので、1 導体 50 km で 12.29 Ω（真値 6 Ω、100 s 後に落ち着く）、3 相 11.4〜11.5 Ω、大地線を導体にすると 15.3〜16.2 Ω。0.1 Hz より上の過渡と 50 Hz の定常には効かない。直流の送電や長い直流分には `fit_frequencies(dc=True)` で当てはめた `phase_domain_line`（同じ線路で 6.00 Ω）を使う（model・python・capabilities）。
* **docs:** 端が毎刻み開閉する線路は 8 回の動作で v0.24.1 の読み方に固定するので、v0.24.1 と同じに発散しうる限界と避け方（#169、numerical-method・capabilities）。台形則で毎刻み開閉する 1,080 通りのうち 29 が発散（v0.24.2 と今で同じ値）、W223 あり 20、なしで完了 7（最大 9.5e8 倍）、止まる 2。前の数え方（1・5・20 刻みごとの 1,080 通り、v0.24.1 26 → 10）とは回路と版が違う。

### 確かめたこと

* OpenDSS からの変換（`python/tests/test_opendss.py`、43 件）: 自作の小さい回路 32 本で定常が潮流と 3.6e-10 pu 以内（島のある 3 本は 1.5e-7 以内。34.5 kV の島の外で 8.5e-6°）、IEEE 13・34・123 節点の配電系統で 1.6e-9・3.9e-10・1.6e-9 pu、角度 8.0e-8・2.1e-8・7.0e-8°。変換した要素を潮流の電圧で動かした電流が Yprim·V（線形の要素）または潮流の電流（負荷と注入）と max|Y|·max|V| の 2e-7 以内。IEEE の配電系統の .dss はこの配布に含めず、無ければその試験を飛ばす。
* OpenDSS の 3 巻線の変圧器（`test_opendss.py` は合わせて 154 件）: 小さい回路 13 本（3 巻線の Y・Δ、Euro、タップと励磁、単相 3 線、2 巻線の昇圧の Y–Δ）で定常が潮流と 3.4e-10 pu 以内（Δ 側が島の 1 本は 3.0e-8）、要素ごとの電流が 1.1e-12 以内。Δ の向きの総当たり 96 本（Δ を含む 2・3 巻線の接続のすべて、定格電圧の順のすべて、ANSI と Euro）で 3.4e-10 pu、要素ごと 1.2e-12。「最も電圧の高い巻線」で決める前の規則では、このうち 20 本（すべて 3 巻線。Y–Y–Δ は 6 本）が 0.99〜1.10 pu・60° ずれた（警告なし）。IEEE 8500 節点（単相 3 線の変圧器 1,177 台、部品 16,680、節点 8,531）は `OPENKEITO_IEEE8500` で走る試験で 3.6e-10 pu・1.9e-8°、変換 約 1 s、20 ms の実行 3〜6 s。
* t = 0+ の 2 つ目の解の直し（#157・#156・#146、`crates/openkeito-core/tests/t0_rounding.rs` に 4 件。どれも直す前の main で落ちる）: 乱数と格子の回路の集まりで、v0.27.0 と比べた。参照解と比べる直流の乱数 21,765 個で、良くなった 49、悪くなった 0。1e-3 を超えて W220 の無いものは 247 → 245。離散式を 200 ビットで解く乱数 5,000 個（5 組）で、良くなった 61、悪くなった 8 と両方ある 1（新しい誤差は自分の値の 2.6e-5 以下）。リンクの極の小さいコンデンサの 2,160 通りで 1e-3 を超えるものが 74 → 0、2 つのリンクを小さいコンデンサでつないだ形の 400 個で 15 → 0、ほかの形（リンク、多段、双極、スタック、変換器など 4,120 回）は変わらない。スイッチと制御の乱数 3,000 個で、始まる・止まるは変わらず、台形則で後の行が 1e-6 を超えて変わった 13 個は、刻み 1/10 の 2S-DIRK に今が近い 5、同じ 8、v0.27.0 が近い 0。例 53 件の CSV 119 ファイルは、そのままでも台形則に変えても v0.27.0 とバイト一致（warnings・events も同じ）。
* W220 の分母（#155・#147、`crates/openkeito-core/tests/dc_inductors.rs` に 3 件）: 参照解と比べる乱数の回路 37,267 個で、v0.27.0 と比べた。偽の W220（参照解とのずれが 1e-6 未満なのに出る）は、従属電源の集まりで 4 → 1、すべて 0 V に近い集まりで 6 → 5、値の幅の広い集まりで 1 → 1、ほかは 0 → 0。1e-3 を超えてずれて W220 が出るものは減らず、警告なしに 1e-3 を超えてずれるものが 3 つの集まりで合わせて 14 減った。例 47 件と `examples/grid_test` の 3 件の出力の CSV（119 個）・警告・事象・`initialization` の数はバイトまで同じ。小さい量を大きい量の横で読む従属電源 4 種の出力を 0.3〜30 % ずらす 24 回はすべて W220（v0.27.0 と同じ）、何も動かさない 1,800 回（大きい L・ループ・リンク）は偽の W220 が v0.27.0 と同じ 0。

## 0.27.0 (2026-12-10)

モデル形式 0.20。同期機の多質点の軸と磁気飽和、誘導機を足す。v0.26.0 の例 45 件と `examples/grid_test` の機器モデル 3 件の CSV（114 個）と `validate` の出力は、この版でも v0.26.0 とバイトまで同じ（新しい例は `torsional_shaft.json` と `induction_motor_start.json`）。

同期機の多質点の軸 `shaft`（#121）。モデル形式を 0.20 に上げる。`shaft` を書かない同期機は今までとビットまで同じで、例 45 件と `examples/grid_test` の機器モデル 3 件の CSV・事象・`validate` の出力は v0.26.0 とバイトまで同じ。

同期機の磁気飽和 `saturation`（#120）。形式 0.20 に足す。`saturation` を書かない同期機は今までとビットまで同じで、例 46 件（`torsional_shaft.json` は飽和を書く前のもの）と `examples/grid_test` の機器モデル 3 件の CSV（117 個）は `shaft` を入れた木とバイトまで同じ。

誘導機 `induction_machine`（#122）。形式 0.20 に足す。同期機の要素を共有する（回転子の dq 軸に巻線 1 つずつ、界磁電圧なし）が、誘導機の無いモデルは今までとビットまで同じで、例 46 件と `examples/grid_test` の機器モデル 3 件の CSV（117 個）・事象・`validate` の出力は飽和を入れた木とバイトまで同じ。

### Features

* **model:** `synchronous_machine` の欄 `shaft`（形式 0.20、#121）。2〜8 の質点を軸の順に書き、ねじれのばね（`stiffness_pu_per_electrical_rad`、pu トルク/電気 rad）と相互制動（`mutual_damping_pu`、既定 0）でつなぐ。`inertia_h_s` の無い質点がちょうど 1 つで、それが発電機（H・自己制動は機械の値。`speed_pu`・`angle_rad` はこの質点）。ほかの質点は `inertia_h_s`、`torque_share`（機械トルクの分担、和は 1）、`damping_pu`。信号 `shaft_speed_<k>_pu`・`shaft_angle_<k>_rad`（質点 k）と `shaft_torque_<k>_pu`（質点 k から k + 1 へ軸 k が運ぶトルク）。`shaft` の無い機械の信号は今の 15 のまま。質点の数・発電機の質点・ばねと相互制動の数・値の範囲・分担の和が 1 から 1e-9 を超えて違うと E283。ねじれの最高の固有周波数 × 刻みが 0.02 を超えると W281（台形則の縮みが 0.13 %）。形式 0.19 以前では E102。
* **core:** 質点の運動方程式は線形なので、刻みの段ごとに質点の速度を三重対角の連立で解く（刻みの係数ごとに Thomas の分解、ω = A⁻¹b − Te·A⁻¹e_gen）。発電機の質点の速度が剛な回転子の速度の場所に入り、刻みの中の反復は変えない。`shaft` が無ければ今の式のまま。定常の初期化（位相の解・`"operating_point"`・`"none"`）は、すべての質点が定格の速度で、軸 k が Tm·(s_1 + … + s_k)（発電機より先は Te を引く）を運ぶねじれから始める。周波数掃引と位相の解は今の ra + jx のまま。線路で分けて解く仕組みと t = 0+ の 2 つ目の解は変えない。
* **examples:** `torsional_shaft.json`（第 1 ベンチマーク（1977）の発電機と 6 質点の軸。2 回線の片方の端の 3 相地絡を 50 ms 後に遮断器で切る。軸のトルクのねじれの振動 15.7〜47.5 Hz）。
* **model:** `synchronous_machine` の欄 `saturation`（形式 0.20、#120）。`open_circuit_curve` は無負荷の飽和曲線の点 `[界磁電流, 端子電圧]`（pu、電圧の昇順、2 点以上、最初の点は空隙線の上）。`q_axis` は必須で `"same"`（L_aq も L_ad と同じ Ks で飽和する。円筒機）か `"none"`（L_aq は飽和しない。突極機）。空隙磁束 ψat（xl の後ろ）の Ks = ψat/(ψat + ψI) を L_ad（と L_aq）に掛ける。ψI/V を点を通る単調な 3 次（Fritsch–Butland。内点の傾きの式は SciPy の PchipInterpolator の説明で確かめた）で結び、最初の点より下は飽和なし、最後の点の先は最後の傾きで直線。点の間を直線で結ぶ道具から粗い表を移すと、界磁電流などが約 2 % ずれることがある（細かい点で表すと近づく。docs/model.md）。ψI または ψI/V が減る曲線（Ks が増える）、`q_axis` が無い、点が 2 つ未満、電圧が増えない、最初の点が空隙線の上にないと E284。空隙磁束が最後の点の電圧の 1.2 倍を超えた実行は W282。形式 0.19 以前では E102。
* **core:** 刻みの段の中で空隙磁束 ψat の 1 変数の根（|ψa(ψ)| − ψ、単調に減る）を括弧の中の Newton で解き、e の導関数は連鎖律（dψat/dt = N/(1 − Ks′M)、M ≥ 0）。定常の初期化（位相の解・`"operating_point"`・`"none"`）は閉じた式（ψat = |V + (ra + jxl)I|、Xqs = xl + Ks·Laq で q 軸、ifd = ψad/(Ks·Lad) + id、Efd は飽和なしの基準で Efd = Ifd）。周波数掃引と位相の解は今の ra + jx″ のまま。線路で分けて解く仕組みと t = 0+ の 2 つ目の解は変えない。`saturation` が無ければ今の式のまま。
* **py:** `openkeito.dynamics.saturation_curve`（Asat・Bsat・ψT1 の形、または S(1.0)・S(1.2) の形を点に直す）と `saturation_factor`（機械と同じ Ks）。`openkeito.transition.machine_inputs` は飽和した機械の Efd を返す。
* **examples:** `torsional_shaft.json` の発電機に飽和（S(1.0) = 0.1、S(1.2) = 0.4、例のために選んだ値。`q_axis` `"same"`）を書き、界磁電流 `ifd` を記録する。

* **model:** 部品 `induction_machine`（形式 0.20、#122）。かご形の 5 次のモデル（固定子と回転子の dq 軸の短絡巻線 1 つずつ、定数は一定。二重かご・飽和・表皮効果はなし）。定数は等価回路の `rs_pu`・`xls_pu`・`xm_pu`・`rr_pu`・`xlr_pu`（機械の定格の pu）と `inertia_h_s`。電動機の向きで 2H dω/dt = Te − T_load(ω)。負荷のトルクは速度の多項式 `load_torque`（`constant_pu`・`linear_pu`・`quadratic_pu`）か制御の信号 `load_torque_signal`（両方は E330）。`neutral` の既定は非接地。`initial_slip`（既定 0）は定常から始めないときの滑り。信号 `speed_pu`・`slip`・`electrical_torque_pu`・`load_torque_pu`・`active_power_pu`・`reactive_power_pu`（母線から受ける向き）・`terminal_voltage_pu`・`stator_current_pu`・`initial_load_torque_pu`。値の範囲は E130。`"zero_state"`・`"operating_point"` は E185。形式 0.19 以前では E102。
* **core:** 回路には rs + jx′（x′ = xls + xm·xlr/(xm + xlr)）の後ろの電圧として入り、刻みの段の中の反復は同期機と同じ。多項式の負荷は段ごとに速度との 2 次式として解く。定常の初期化は、x′ の後ろの電圧 E を源とする位相の解（行列は変わらない）を、解いた端子電圧のテブナン等価のトルク・滑り曲線の安定な側で Te(s) = T_load(1 − s) を満たす滑りから E を直して繰り返す（変化 1e-13 pu まで）。弱い回路で単純な代入が遅い（0.05 + j0.5 pu で 151 回）ので、直前 2 回の解から端子電圧の応答 V = a + bE を覚えて滑りを解く（3 回）。割線の 2 歩続けて E の変化が大きくなったら単純な代入に戻る。滑りが無いときは最大トルクの滑りで止まり E331（そこではトルクが平らなので E の変化 1e-6 で打ち切る）。回数は `summary.json` の `initialization.phasor_solutions`。負の負荷では発電機として同期速度より上で回る。安定な側に解が無いと E331、定常で端子に電圧が無いと W330（`initial_slip` で磁束なしから。端子での回路の短絡電流が機械の無負荷電流の 1/10 に届かないときも、つまり `off_resistance_ohm` のある開いた遮断器の後ろも）、速度が −0.01 pu より下がった実行は W331（静止からの投入の直後の小さい逆回りでは出ない）。`load_torque_signal` のときは `initial_slip` での定常から始め、信号は Te から始まる。周波数掃引は rs + jx′。
* **web:** 誘導機の記号（M 3~）。
* **examples:** `induction_motor_start.json`（0.5 MVA の電動機を弱い母線で静止から直入れ始動し、ファンの負荷（制御の信号）を 2.5 s で 1.5 倍にし、3.2 s から 100 ms の 3 相故障で電圧を 0.62〜0.70 pu に下げる。始動電流は定格の約 4 倍（最初の山 5.8）、1.9 s で加速し、母線電圧は 0.80 pu まで下がる）。

### 確かめたこと

* 誘導機（#122、`crates/openkeito-core/tests/induction.rs`、19 件。機械は試験のために選んだ 0.5 MVA、rs 0.03・xls 0.1・xm 3.0・rr 0.025・xlr 0.1 pu、H 0.5 s）: 無限大母線の定常の滑りが等価回路と 2.8e-17 以内、1 s の動きは 100 µs で負荷 0.25〜1.0 pu に台形則 7.4e-8〜6.2e-7、2S-DIRK 3.6e-8〜3.0e-7（刻みを半分で 1/4.00）、無負荷 1e-14。0.005 + j0.05 pu の後ろで負荷 0.78 pu に 5.5e-7・2.7e-7、0.05 + j0.5 pu の後ろで最大トルクの 0.9 倍（端子電圧 0.74 pu）に 3.8e-6・1.8e-6（位相の解 3 回）。同じ源の 4 台（負荷 0.2〜0.78 pu）で位相の解 48 回。負の負荷 −0.5・−1.0 pu で滑り −0.0131・−0.0263、動き 7.8e-8・2.3e-7。最大トルクを超える負荷（無限大母線で 2.5・−3.5 pu、0.05 + j0.5 pu の後ろで 0.6 pu（回路が出せる最大 0.526 pu）、0.5 + j5 pu の後ろで 0.78 pu）は E331。無負荷の自由加速（0.6 s）が 4 次の Runge–Kutta（2.5 µs）の解と、100・50・20 µs で電流 7.9e-4・2.0e-4・3.2e-5 pu（台形則）、2.9e-4・7.2e-5・1.2e-5 pu（2S-DIRK）、速度 1.0e-4・2.6e-5・4.1e-6 pu と 5.2e-5・1.3e-5・2.1e-6 pu、段あたり 2.0 回の解。参照の 2 つの座標（回転子・同期）の差 5.7e-12。拘束（H = 1e6）の定常は t = 0 の電流が滑り 1 の等価回路のとおりで、振幅の誤差は 2S-DIRK で 100 µs で 1.15e-5、50 µs で 2.9e-6（台形則は周波数の誤差 (ω0h)²/12 の 8e-5）。信号の負荷は `initial_slip` 0.02 から始まり、1 s の動き 1.4e-7。開いた遮断器の後ろでは W330 で静止から始まる（`off_resistance_ohm` が 10·|Z(0)|·V²/S Ω を超えるとき。試験の 0.5 MVA の機械では 0.4 kV で 9.9 Ω、3.3 kV で 675 Ω で、1e3〜1e9 Ω、負荷あり・なしで確かめた。それより小さいと回路が機械を励磁できるので定常があり、負荷ありでは E331 になりうる）。静止から定数の負荷（始動トルクの 5・20・50 %）で入れると速度の最小は −6.4e-5・−3.7e-4・−1.2e-3 で W331 は出ない。線路で分けた回路は 1・3 スレッドでビットまで同じ（軸と飽和の同期機と誘導機を 1 つのモデルに入れたものも）。t = 0 の故障で t = 0 の信号は初めのまま。周波数掃引は負荷によらない。
* 磁気飽和（#120、`crates/openkeito-core/tests/saturation.rs`、11 件。機械は Kundur の例 3.1・3.2、曲線は試験のために選んだもの）: 界磁電圧を点の値に保った開放の電圧が、0.002 下から 90 s で点の電圧と 4.9e-8 以内（V = 0.9・1.1・1.3 で −1.35e-8・−2.83e-8・−4.83e-8）。点（0.9〜1.2）から始めると界磁電圧は点の界磁電流と 2e-12 以内、電圧の動き 3〜4e-9（飽和なしと同じ）。無限大母線（P 0.9）の運転点の Efd は閉じた式と 1e-9 以内（2.1142007、飽和なし 2.0287629。点を直線で結ぶと 2.120272、元の指数の形で 2.114252）、`"operating_point"` でも同じ。1 s の速度の動き 6.7e-7（飽和なし 6.8e-7）。70 ms の 3 相地絡と負荷遮断（`q_axis` same・none、0.4 s、100/50/25 µs）の差の比は界磁電流が両方式で 3.97〜4.89、端子電圧が台形則で 3.70〜4.38（2S-DIRK の端子電圧は電流零点での遮断のため飽和なしでも 5.45・0.69 とそろわず、飽和ありで 1.67〜2.99・0.66〜0.68）。段の反復は最大 4、空隙磁束の根の Newton は 477 457 段で最大 8（ほとんど 3〜4）。空隙線の上の曲線は飽和なしと 1.3e-12 以内。t = 0 の故障で t = 0 の信号が 1e-14 以内。線路で分けた回路は 1・3 スレッドでビットまで同じ。周波数掃引は飽和の有無で同じ。Python（`python/tests/test_saturation.py`）: `machine_inputs` の Efd が実行の `initial_field_voltage_pu` と 1e-9 以内（same・none、位相の解・`"operating_point"`）、`saturation_curve` の点の 3 次が指数の形と 0.9〜1.45 で 2.8e-4 以内。
* 多質点の軸（#121、`crates/openkeito-core/tests/shaft.rs`、11 件）: 試験の軸はすべて第 1 ベンチマーク（IEEE SSR Task Force 1977）の Table III の 6 質点（60 Hz）。閉じた式の固有周波数は 15.712・20.211・25.547・32.285・47.456 Hz で、論文の Table IV（モード 1〜4: 15.71・20.21・25.55・32.28）と 1.4e-4 以内。自由な軸（Te = 0、Tm を 0 → 0.5）が線形の常微分方程式の解と、最大誤差 / 振幅で台形則 1.30e-3・2S-DIRK 6.28e-4（100 µs）、3.24e-4・1.57e-4（50 µs、比 4.00）。最小二乗で合わせた固有周波数（2 s）は閉じた式より台形則で 8.1e-6〜7.4e-5、2S-DIRK で 3.9e-6〜3.6e-5 短い（2 つの方法の安定関数の縮みと 3 桁まで同じ）。無限大母線の定常（Tm 0.9）で t = 0 の軸のトルクが分担の累積 × Tm（発電機より先は 0）と 1e-12 以内、1 s の動きは軸のトルク 6.2e-5（2S-DIRK）・1.4e-4（台形則）、速度 1.2e-6・2.6e-6（固定子と線路の積分の誤差、(ω0h)² の程度。剛な回転子と同じ）、`"operating_point"` でも同じ、W220 なし。K = 1e4 の 2 質点と同じ慣性の剛な回転子が 70 ms の故障を通して速度 3.6e-4・角 2.1e-4 rad・電流 8.3e-4 pu の差（50 µs）。線路で 2 つに分けた回路は 1 スレッドと 3 スレッドで行がビットまで同じ（2 方式）。周波数掃引は `shaft` の有無で同じ。t = 0 の故障でも t = 0 の信号は初めの状態のまま。W281 のしきい値は 0.02（台形則の縮み 0.13 %）。

## 0.26.0 (2026-12-10)

制御の信号で値が変わる `controlled_inductor`・`controlled_capacitor`（#118）。モデル形式を 0.19 に上げる。新しい部品を使わない例 42 件の CSV は v0.25.0 とバイトまで同じ。

負荷の周波数の特性と制御ブロック `frequency_meter`（#76）。形式 0.19 に足す（新しい欄とブロックを書かないモデルは今までと同じ）。

部分の初期化（#119）。形式 0.19 に足す。新しい値を使わない例 44 件と `examples/grid_test` の機器モデル 3 件の CSV は、上の 2 つ（制御で値が変わる L・C と負荷の周波数の特性）を入れた木とバイトまで同じ。

### Features

* **core:** `controlled_inductor`・`controlled_capacitor`（形式 0.19）。値は格子点での信号を 1 刻み遅れて直線でつないだもの（制御の電源と同じ）。保つ量を `keep` で選ぶ: インダクタは `"current"`（既定、v = L(t) di/dt）か `"flux"`（v = dψ/dt、i = ψ/L(t)）、キャパシタは `"voltage"`（既定）か `"charge"`。段の時刻の値で段の式を解き、行列の値との差は動作点の反復で源として足す（0.1 % を超えたら分解し直す）。値が変わらなければ何もしない。一定の信号は `inductor`・`capacitor` とビットまで同じ（電流・電圧を保つ形）。定常（フェーザ）・周波数掃引・直流の部分（短絡・開放）は初期値。t = 0+ の 2 つ目の解は t = 0 の信号の値。
* **model:** 2 部品の検証: 最小が正でない・最大や初期値が範囲の外（E130）、最大 ≤ 最小（E132）、段の導電率 1/(αL)・αC が限りの値で有限でない（E130）。形式 0.18 以前では E102。範囲の外の信号は限りで止め、W272 が数える（`controlled_resistor` と同じ。文を 3 部品に広げた）。
* **web:** 2 部品の記号（コイル・極板と、操作部への破線）。
* **examples:** `current_dependent_reactor.json`（測った電流の特性でインダクタンスが下がるリアクトル。電圧の零点で投入し、6.8 A まで上がる間に 20 mH から 12 mH に下がり、3.9 A に落ち着く）。
* **model:** `voltage_dependent_load` の欄 `frequency_dependence`（形式 0.19、#76）。P = P0·p(u)·(1 + Kpf·Δf)、Q = Q0·q(u)·(1 + Kqf·Δf)、Δf = (f − f0)/f0（`active_per_pu_frequency`・`reactive_per_pu_frequency`、pu/pu、既定 0）。因子は p(u)・q(u) 全体に掛ける（IEEE Task Force 1993 の形。1995 の標準のモデルは指数の項だけ）。無効電力のインダクタンス・キャパシタンスも f に合わせ、Q は f で保つ。`frequency_signal` で測る代わりに信号の周波数（Hz）を使える。偏差は `maximum_deviation_hz`（既定 0.1·f0）で切り、`time_constant_s`（既定 0）の 1 次遅れを通す。|K|·最大偏差/f0 ≥ 1、負の時定数、範囲外の最大偏差は E130。信号 `<負荷>.frequency_hz`。
* **core:** 周波数は相電圧の正相の 1 周期の DFT の角の、1 周期前との差（Phadke・Thorp 2008、4.2 節）。正相が定格の振幅の 5 % 未満の間は角を最後の偏差で進める。定常から始めると解いたフェーザで過去を埋め、電源の周波数（f0 以外でも）から始まる。負荷の測る型は `crate::frequency` にあり、ブロックと共用。
* **model:** 制御ブロック `frequency_meter`（形式 0.19）。三相の量の正相の周波数を負荷と同じ測り方で出す（`rated_frequency_hz`、`rated_amplitude`、`time_constant_s`、`maximum_deviation_hz`）。1 周期に 20 刻み未満は E130。
* **cli:** `frequency_dependence` のある負荷があると summary に `load_frequencies`（負荷ごとに、偏差を切った格子点の数 `limited_points`）。
* **web:** `frequency_meter` の記号（`f⁺`）。例 `load_frequency.json`（`load_step.json` の 2 つの孤立系を両方定電力にし、片方の Kpf を 2.0 に。最下点 0.802 Hz が 0.699 Hz に浅くなる）。
* **core:** 部品の `"initialization": "zero_state"`（形式 0.19、#119）。`inductor`・`capacitor`・`controlled_inductor`・`controlled_capacitor`・`coupled_rl`・`three_phase_load`・`voltage_dependent_load` が受け付ける（制御の 2 部品は、一定の信号なら固定の部品とビットまで同じ）。部品を定常（位相の解と直流の部分）に入れて解き、t = 0 にその部品の状態だけを 0 にする（インダクタンスの電流、キャパシタンスの電圧、前の段の微分。`voltage_dependent_load` の電圧の窓は定常のまま）。網のほかの状態、したがって同期機の固定子の電流は t = 0 に定常のまま。`"exclude"` と違い、網はその部品を除いた定常から始まらない。
* **core:** `synchronous_machine` の `"initialization": "operating_point"`（形式 0.19、#119）。位相の解には `"include"` と同じく入り、回転子（磁束・角・速度）、界磁電圧、機械トルクは `operating_point` から（`"none"` と同じ始め方）、固定子の電流だけ位相の解から置く。t = 0 の `initial_field_voltage_pu`・`initial_mechanical_torque_pu` は網が潮流と違っても `transition.machine_inputs` の値になる。
* **core:** どちらかの値があるモデルでは W220 を出さない（定常から外れて始まるのを頼んでいるため）。summary の `initialization` に `zero_state_components`、`operating_point_machines`、`operating_point_current_difference_pu`（固定子の電流の位相の解と運転点の差の最大、定格の電流の pu）。
* **model:** 受け付けない部品の `"zero_state"`・`"operating_point"` に E185。`zero_state` の部品のインダクタンスの両端が、t = 0+ の回路（抵抗・キャパシタンス・電圧源・t = 0 に閉じたスイッチ・変換器がつなぎ、線路の端は地へ、インダクタンス・変圧器・同期機・電流源・故障・開いたスイッチ（開の抵抗があっても）・ダイオード・制御スイッチ・サイリスタはつながない）で同じ集まりに無い（地の集まりにも無い）ときに W187。電流の段の行き場が無く、t = 0+ の電圧が 1/刻みで育つ。
* **model:** 例 `partial_initialization.json`（2 機が運転点から、中間の母線の直列の R・L の負荷が 0 から。t = 0 の固定子の電流は定常のまま、1 ms 以内に母線の電圧が振幅の 1.4 倍）。

### 確かめたこと

* ランプ（直列の R・L の正弦の回路、0.6 から 1.2 pu へ半余弦で 20 ms）: 2S-DIRK 2.44e-5・6.09e-6・1.52e-6、台形則 5.39e-5・1.35e-5・3.37e-6（100・50・25 µs、どちらの保つ量でも）。前もって測った値と同じ。
* 直流の閉じた式（t = 0 の投入から 10 mH を 5 ms で 2 倍）: 2S-DIRK 4.13e-5・1.03e-5・2.57e-6（50・25・12.5 µs、電流を保つ。磁束を保つと 2.98e-5）、台形則 1.07e-4（磁束 7.67e-5）。大半は固定の素子にもある投入の指数関数に対する方式の誤差（3.74e-5・7.67e-5、1 ms で最大）で、ランプはそれを 1.11 倍・1.39 倍にする。前もって決めた目安 2e-5 は固定の素子でも満たせない。投入の過渡が消えたあと（10→15 ms）のランプだけの誤差は、磁束を保つ形で 2S-DIRK 5.94e-6・1.48e-6・3.71e-7、台形則 1.56e-5（電流を保つ形は直流の定常が動かない）。
* ステップ（10→15 mH、10 µs）: 保つ量は閉じた式どおり（2S-DIRK 1.5e-6・8.0e-6、台形則 3.1e-6・1.5e-4）、もう一方は 1.50008・0.66796 倍に跳ぶ（閉じた式 1.50008・0.66797）。エネルギー: 電流を保つと −0.4220026 J（−½∫i² dL = −0.4219917）、磁束を保つと +0.3170893（+0.3170989）。
* 値が 1 刻みで 1000 分の 1 になり戻る: 電流を保つ形は閉じた式と 4.4e-3・4.5e-3、磁束を保つ形は有界（635 A・392 A、本当の山は約 7400 A）で、戻ったあと 1 µs の解と 4.6e-4・9.7e-3。
* 刻みの途中の開閉（interpolated）でランプの 2 次が残る（2.43e-4・6.10e-5・1.53e-5、40・20・10 µs）。線路で 2 つに分けた回路は 1 スレッドと 2 スレッド（`use_threads` で強制）でビットまで同じ（2 方式 × 開閉 2 通り × 保つ量 2 通り）、2S-DIRK の格子の開閉では分けない解と丸めの差。
* 一定の信号で固定の素子とビット一致（16 通り）。定常は I = V/(R + jωL0 + 1/(jωC0)) と 1e-9、W220 なし。
* 周波数の特性（#76、`crates/openkeito-core/tests/load_frequency.rs`、12 件）: 76-1 Kpf = Kqf = 0 で 50 Hz の信号を与えた負荷が欄の無い負荷と行ごとにビット一致（故障あり、定常の有無）。76-2 電源の周波数 50 → 50.5 Hz で P・Q が P0·1.02・Q0·0.99 と 2.4e-7・2.1e-5、50.5 Hz の電源に定常から始めて 1.4e-5・2.1e-5（誘導性・容量性、両方の積分法）、測った周波数は 50.5 Hz と 5.4e-7 Hz。76-3 1 Hz/s のランプを 20 ms の遅れで 8.4e-9 Hz、5 次 5 %・7 次 3 %・逆相 30 % で 50 Hz は 2.0e-11 Hz、49.5 Hz は 2.0e-4・1.5e-3 Hz。76-4 孤立系の同期機（垂下 5 %）で準定常の偏差が閉じた式と 4.4e-4（Kpf 0）・4.7e-4（Kpf 2.0）、最下点 0.461 → 0.426 Hz。76-5 負荷の母線の 100 ms の故障で、三相 0 V は 0 Hz、三相 0.3 pu・−30° は 4.17 Hz、1 線地絡 0.56 Hz、線間 1.02・1.20 Hz（1 + Kpf·Δf ≥ 0.952）、除去の 0.040 s 後に 0.01 Hz 以内。76-6 `frequency_meter` と負荷の中の測り方、それを `frequency_signal` にした負荷の電流が 1.4e-14 Hz・4.5e-16（静止からは初めから、定常からは 2 周期後から。その前は 2.5e-7 Hz）。
* 部分の初期化（`crates/openkeito-core/tests/partial_init.rs`）: 理想の電源の直列の R・L（τ = 9.5 ms）を `zero_state` で、投入の閉じた式とピークの 4.9e-6（2S-DIRK）・2.8e-5（台形則）以内（50 µs）。同期機の回路（内部 0.003 + j0.2、公称 π 0.02 + j0.3・B/2 = 0.1、直列の負荷 0.9 + j0.3）で、t = 0 の電源の電流が定常と定格のピークの 2.5e-8 以内（最初の行は小さい区間で解く）、20 ms の母線の電圧の最大が振幅の 1.839・1.839・1.835 倍（10・50・100 µs。前もって測った値 1.839〜1.843）。線路の C が無いと W187、電圧は 50 µs で 1.1e7 倍、10 µs で 5.7e7 倍。C が t = 0 に開いた `three_phase_switch` の向こうにしか無いときも W187 で同じ倍率（閉なら 8.50・8.59 倍で W187 なし）。2 機（x″d 0.23・x″q 0.25、運転点は潮流を 3 桁に丸めたもの）で Efd・Tm が運転点の値と 2.2e-16 以内（固定子の電流の差 3.5e-4 pu）、t = 0 の固定子の電流が定常と 1.1e-8 pu 以内、1 ms 以内に端子の電圧が振幅の 1.34・1.37 倍。t = 0 の端子の電圧は x″d・x″q によらず位相の解で、`"include"` とビットまで同じ（x″d = x″q でも x″d 0.23・x″q 0.25 でも）。違うのは回転子の内部電圧 E″ で、2 つの始め方は最初の刻みから分かれる。`python/tests/test_machines.py` で `transition.machine_inputs` と 1e-9。

## 0.25.0 (2026-12-10)

相の領域の周波数依存の線路 `phase_domain_line`（#117）、その当てはめと受動性の強制の Python と、grid-forming の残り（#123）。モデル形式を 0.18 に上げる。新しい部品を使わない例 41 件の CSV は v0.24.2 とバイトまで同じ。

### Features

* **core:** `phase_domain_line`（形式 0.18）。変換を使わず、特性アドミタンス Yc と、電流の波の伝搬関数 H を遅れの組 g ごとの P_g(s)·e^{−sτ_g} の和として、共通の極をもつ N×N の有理関数の行列で持つ（Morched・Gustavsen・Tartibi 1999、Gustavsen・Nordstrom 2008 の形）。各端は Yc と任意の受動性の補正 Yp（端ごとの並列のアドミタンス。波には入らない）を段で解き、つなぎは組ごとに遅れだけの `bergeron_line` の履歴（同じ位置の 3 次、動作の印、両端で同じ読み方、8 回で固定）を持ち、P_g を段ごとに畳み込む（f は直線、`frequency_dependent_line` と同じ）。組には省略できる定数項がある。定常は当てはめた関数の 2 端子対（補正を含む）。直流のモデルは無い（定常の直流の部分では E184）。当てはめの Python は次の PR。
* **model:** `phase_domain_line` の検証: 行列の大きさ・有限・対称、極と留数、左半面、組が無い、段の係数での導電率の行列が正定値でない（E234）。当てはめの記録が規則の外（Yc・H の誤差 1e-3、2 端子対 3e-3、補正 1e-5、残留電荷 1e-2、W236）。2 端子対の 2 つの半分のエルミート部に負の固有値（受動でない、W237）。台形則で 2/刻みより速い Yc・補正の極（W238）。H の留数が極の 10 倍を超える（W239）。組の遅れにも E230 と W235。
* **cli:** summary に `phase_domain_lines`（組の遅れ、極の数、補正の極の数、当てはめの記録）。
* **web:** `phase_domain_line` の記号（両端に棒のある長方形と `H(ω)`）。
* **py:** `openkeito.line_constants.fit_phase_domain_line`（#117）。線路定数の表から `phase_domain_line` を当てはめる。Yc は全要素で共通の極、H は遅れの近いモード（最高周波数で 0.5 µs、次に 0.1 µs）を組にし、組ごとの極と遅れのあと全組の留数を相の領域で一緒に解く（特異値は最大の 1e-6 未満を捨てる。Gustavsen・Nordstrom 2008）。漏れ G = C/T（30 秒）と 0 Hz の点（`fit_frequencies(dc=True)`）。受動でなければ両端に帯域通過の小さいコンダクタンスを足す（対角のブロックだけ。Gustavsen 2008、Deschrijver・Gustavsen・Dhaene 2009）。極の数は規則で選ぶ: H 1e-3、|R/p| 10、0 Hz と基本波の 2 端子対 3e-3、補正 1e-5、残留電荷の減りが漏れだけとの差 1e-2。満たす候補が無ければ一番近いものを、残留電荷の減りの数字つきの警告とともに返す（検証で W236）。JSON は丸めずに書く（10 桁以上が要る）。`openkeito.rational` に `RationalMatrix` と `common_poles`。
* **py:** 例 `double_circuit_line.json`（非撚架の 2 回線 6 相 100 km、片方の回線を投入し、開いたもう片方の誘導電圧を見る）。
* **model:** grid-forming の欄 `limit_gain_scaling`（形式 0.18、#123 の (a)）。制限中の周波数のループの利得の縮小を、`"current_share"`（既定。今までの ρ = min(1, 上限/|i_v|)）か `"voltage_reference"`（Qoria ほか 2020b の式 (25)、ρ = min(1, |1 − z_l i|)。z_l は電流制限の仮想インピーダンス。min はこちらで足した）から選ぶ。信号 `limit_gain`。仮想インピーダンスの制限が無いと ρ がいつも 1 なので、`"saturation"` との組は新しい E293。周波数のループは測った電力でなく `p_virtual` を使うので、式 (25) を選んでも原典と同じ制御にはならない（docs）。
* **model:** grid-forming の仮想インピーダンスの `threshold_pu` の既定を、形式 0.18 から max(1, 運転点の電流 |S|/V)にする（#123 の (b)）。運転点が無いか、その電流が `current_limit_pu` 以上なら 1。前の版のモデルは読むときに 1 を入れる（`switching` の既定を 0.10 で変えたときと同じく `read.rs` で）。根拠は運転点にとどまることだけで、故障からの戻りは約束しない。既定は実行ごとの運転点から決まるので、運転点を振る一括計算ではしきい値（と既定の利得）も動く。電流が 1 を超えるときは、その 1 + 1e-6 倍にする（定常の電流が丸めで |S|/V より 1e-16 大きくなり、最初の行で仮想インピーダンスが働く（R = 2.4e-16、`limit_active` = 1）のを避けるため）。
  * **形式の版を上げると既定が変わる**: `threshold_pu` を省いた形式 0.17 以前のモデルの `version` を 0.18 にする（例えば `phase_domain_line` を使うため）と、運転点の電流が 1 を超える変換器はしきい値が変わり、実行が変わる（W297 も出なくなる）。前の版と同じに走らせたいときは `"threshold_pu": 1` を書く。W297 の hint も、しきい値を省くこと（0.18 で）を最初に勧めるようにした。

### 確かめたこと

* 損失なし（Yc と P_g が定数、`bergeron_line` のモードを行列で書いたもの）で `bergeron_line` と 2.1e-14 以内（1・3・4 導体、両方の積分法、定常の有無、刻みの整数倍とそうでない遅れ、刻みの途中の閉じ）。`frequency_dependent_line` のモードを行列で書いたもの（2 導体、直交でない変換）で、その線路と 1.6e-14 以内、定常は 1e-12。
* 定数の変換で対角にならない 2 導体（組 2 つ、対称でない留数の行列、定数項）が、同じ関数の周波数領域の解と、刻み 1・0.5・0.25 µs で 2.0e-3・6.9e-4・1.4e-4（2S-DIRK、ほぼ 2 次）。
* 開発の途中の当てはめで、線路定数の厳密解（数値ラプラス逆変換）との rms（列の最大値に対する %）: 非撚架 2 回線 6 相 200 km の段 0.030 %（0.2 µs）・0.608 %（10 µs）、三相投入 0.059 %（2 µs）、3 相 50 km の段 0.171 %（0.2 µs）・0.700 %（1 µs）、6 相・3 相 2 km 0.475・0.631 %、台形則 0.209〜1.441 %、刻みの途中の閉じ（θ = 0.1〜0.9 の平均）0.157〜0.804 %。どれも前もって決めた条件の内。
* 分けて解く 3 通り（分けない・線路ごと 1 スレッド・3 スレッド）と、12 母線の環（線路ごと 1・4 スレッド）でビットまで同じ。分けない環との差は 2S-DIRK 4.3e-14、台形則 5.7e-11。
* 送電中の 1 線地絡（6 相 20 km、回線 2 は浮き、0.1 Ω、電圧の零点、5 µs、100 ms）で厳密解と 0.168 %（浮いた回線）。電圧の頂点での地絡では浮いた回線が 1.31 % になる（方式の性質。開発の途中の実装も同じ値。1 µs で 0.21 %）。
* 発散: 開発の途中の当てはめの集まり（450・440・9 通り、10 万刻み、両方の積分法、1,798 回）で 0 回。P_g を刻み全体で畳み込むと 2S-DIRK で非有限になった 6 相 2.9 km の線路は、段ごとの畳み込みで有界（その周りの 300 通りで、刻み全体の畳み込みは 30 回発散、段ごとは 0 回）。
* 当てはめ（`python/tests/test_pd_line.py`）: 3 相 1・2・5・50 km と 2 回線 1・2・5・200 km が規則の内で、細かい格子で受動。ソルバで厳密解と 2 回線 200 km 0.027 %（0.2 µs）、3 相 50 km 0.172・0.700 %（0.2・1 µs。`fit_line` の `frequency_dependent_line` は 0.220・0.662 %）。残留電荷が 0.105〜0.995 秒に減る割合が当てはめた関数と 0.04 ポイント以内（漏れだけで 2.96 %）。5 km 以下の 2 端子対で短絡電流 0.066 %・充電電流 0.52 % 以内。直流の抵抗は 0 Hz の点で 1.3e-6 以内（10 桁で 1.3e-5、6 桁で 0.12 ずれる）。
* 乱数の線路 60 本（種 41・43）: 59 本が規則の内（|R/p| 4.2 以下、補正 6.3e-6 以下、残留電荷の差 0.98 % 以下、細かい格子で受動、2 万刻みで有界）。外れた 1 本は 3 相 3.8 km・3000 Ω·m（差 1.59 %）。段の応答は min(1 µs, τ/4) で 60 本中 21 本が 1 % 以内、その 1/10 の刻みで残り 39 本中 37 本が 1 % 以内（1.2・1.5 km の 2 本が 1.17・1.07 %）。5 km 以下 22 本の充電電流は 19 本が 1 % 以内（最大 2.3 %、5 Hz）。超えた 3 本の原因は受動性の補正（コンダクタンス）で、補正を外すと 0.09〜0.19 %。規則の 2 端子対の検査は補正の前なので、これを見ない。乱数 210 本（別の種 71・73・79・89・97 を足した。0.5〜385 km）では規則の内 198 本、5 km 以下 111 本のうち充電電流 1 % 超は 12 本（規則の内 10 本、最大 2.51 %、5 Hz 付近）。規則の 2 端子対を補正のあとで測る形も試した（規則の内 189 本、1 % 超 7 本、規則の内でも 5 本残る）が、採らなかった。
* `limit_gain_scaling` と `threshold_pu` の既定（#123）: 端子の故障の準定常で、`"voltage_reference"` の ρ が式 (25) を代数の電流で求めた値と 3.1e-4（短絡比 10、故障抵抗 1e-4 pu）・4.7e-3（短絡比 1.2、1e-3 pu）。欄を書かない実行と `"current_share"` を書いた実行は行ごとにビット一致。運転点が 1 pu を超える 16 通り（短絡比 10・3、ドループと仮想同期機、(P, 上限) = (1.05, 1.1)・(1.05, 1.2)・(1.1, 1.2)・(1.15, 1.5)）で、運転点に 5 s とどまるのは形式 0.17 の既定（しきい値 1、W297）で 4、形式 0.18 の既定で 16（電力は 3e-5 pu 以内、警告なし）。運転点が 1 pu 以下では既定は 1 のままで、0.17 とビット一致。例 44 ファイル（`examples/grid_test` の 3 つを含む）の CSV 104 ファイルは、この変更の前とバイト一致（しきい値を省いた例は無い）。
* 計算時間: 6 相 200 km（Yc 18 極、4 組 × 10 極、補正 2 極）で 1 刻み 9.2 µs（2S-DIRK）・4.6 µs（台形則）、線路の電流 12 列も出力すると 11.1・6.6 µs。同じ回路の 6 導体の `bergeron_line` は 0.60・0.32 µs（AMD Ryzen 9 9900X、WSL、5 回の中央値）。

## 0.24.2 (2026-12-10)

既定の 2S-DIRK で `bergeron_line` と `frequency_dependent_line` が L と C の組み合わせによって発散する（#161）の直しと、v0.24.1 で線路で分けた回路に入った約 2 % の遅れ（#163）の直し、#161 の直しが線路の計算に足した時間の大半を取り戻す直し。モデル形式は 0.17 のまま。線路を含む例 6 件の CSV が変わる（下）。ほかの例 35 件の CSV と、全 41 件の summary の status と warnings は v0.24.1 と同じ。

### Bug Fixes

* **core:** 遅れた値を、刻みの中の同じ位置の 4 刻み（k−1〜k+2 刻み前、k = ⌊τ/h⌋）から 3 次の Lagrange（真ん中の区間）で読む（#161）。今までは 2S-DIRK の 2 つの段の標本（γh と h）の間を直線で結んでいたので、段ごとに違うフィルタになり、受動な回路が増え続けた。#161 の 3 回路（`bergeron_line` 50 km を 10.38 mH と 22.99 nF で挟んで 51.37 µs、18.29 mH と 34.54 nF で 127 µs、`frequency_dependent_line` 2 km を 0.1122 mH と 2.463 nF で挟んで 2.887 µs、10 万刻み）は、9.9e241・1.8e284・非有限（E201）→ 有界（最後の 2 窓 / 4〜8 窓 = 0.81・1.00・1.00）。台形則も同じ式で読む。`bergeron_line` と無損失の線路は、読み方の性質から有界と言える。有理関数の Yc と P の `frequency_dependent_line` は数で確かめた範囲（下）。
* **core:** `frequency_dependent_line` の P の畳み込みを段ごとに持つ。段 c·h の状態は 1 刻み前の同じ位置の状態から、f をその段の 1 刻み離れた 2 つの値の直線として 1 刻み分進める。これは f を同じ段の値の折れ線（三角の核）として P と厳密に畳み込むことなので、P 全体で |P_d| ≤ sup|P| が言える（留数の符号によらない）。同じ段の 3 刻みを通る 2 次も試したが、重みの 1 つが負で、all-pass の P（|P| = 1）で |P_d| が 1.15 になり、L と L の間などで発散した（2S-DIRK 128 / 598、台形則 72 / 300。直線では 0）。
* **core:** 開閉の動作の直後の値（2 つ目の標本、印）は、動作が起きた部分（線路で切った部分。分けて解くかによらずモデルから決まる）の線路の端に置く。読む 4 刻みに、どちらかの端の部分の動作か t = 0 があれば、その読みは両端とも隣どうしの直線で読む（印より後は動作の後の値）。動作の刻みは動作の時刻で分かれ、同じ位置の標本が無いため。両端の動作が合わせて 8 回になった線路は、それから先ずっと遅れた値を v0.24.1 の読み方で読む。両端が同じ部分にある線路（環、端から端への抵抗など）は 1 回の動作を両端で 2 回と数え、4 回で固定する。固定したあと、`bergeron_line` は v0.24.1 と同じになる。`frequency_dependent_line` は P の段ごとの畳み込みを続けるので、v0.24.1 とは同じにならない（最初の遅れの間に固定した試しで、無損失 3 導体で値の 0.7〜1.4 %、当てはめた 1 導体で 1.5〜3.7 % 違う）。
  * 片方の端だけ今の読み方、もう片方は 3 次、という混ざった読みは、無損失の線路の 1 刻みの行列で 90 通り中 7 通りが固有値 > 1 になる（両端 3 次は 0）。実際に、ほとんど電流の流れないスイッチ（1e9 / 1e10 Ω）を片方の端で数刻みごとに開閉すると、v0.24.1 で減衰する回路が発散した（`"grid"` で 6 万刻みで 6.7e72）。
  * 両端そろえても、読み方が k 刻みごとに入れ替わると増える（k = 10 で 90 通り中 5、k = 20・50 で 2。今の読み方を 40 刻み長く保っても k = 50 で 1）。8 回で固定するのは、入れ替わりを数回にとどめるため。
  * 印だけで決めると（20 刻みに 1 つ、ほかの動作は 3 次）、電源と直列のスイッチを 2〜3 刻みごとに開閉する回路が、v0.24.1 で有界なのに発散した（7,200 通りで 9 件）。
  * 分けた計算は分けない計算と丸めの範囲で同じまま（環状 12 分割、2S-DIRK で 3.2e-13）。
* **core:** 遅れが刻みの整数倍で、格子点に動作があるとき、2S-DIRK は刻みの終わりで動作の前の値を読む（跳びは次の刻みの段から入る）。台形則は今までどおり動作の後の値。無損失 τ = 7h、格子点で閉じ、遠端が C・L ∥ R・L ∥ C の回路で、刻み 1/40 の解との差（跳びの行を除く rms）は 2S-DIRK 0.04・0.03・0.06 %、台形則 0.72・0.64・0.94 %。
* **model:** 遅れが 1 刻みより長く 2 刻みより短い線路に W235（3 次が使えず、2 刻みの間の直線で読む）。
* **core:** 実行の終わりに、出力の列の値がまだ速く増えているとき W223（最後の 5 つの 1/20 で最大値が 2 倍ずつ以上増え、最後の 1/20 の最大が、その列が 0 でなくなった最初の 1/20 の 1e3 倍を超える）。`status` は変えない。下の「発散の比べ」の、別に作った比べの回路の集まり（約 2 万回の 2 倍、両方の版）で、1e3 倍より大きく増えた 88 回のうち 85 回に出て、有界な 29,898 回では 0 回。

### Performance Improvements

* **core:** 3 次の読みで、印の無い完了した刻みの、正規の段の位置での両端の値を、刻みの終わりに 1 回だけ求めて取っておき、読むときはそれを足す（#161 の直しの遅れ、#163）。今までは段ごと・モードごと・端ごとに 4 刻みの標本を探していた。完了した刻みの標本は動かない（`restore` は刻みごと消し、動作の後の値を置き直す標本は印のある刻みにある）ので、結果はビットまで同じ（例 41 件の CSV・status・warnings・events・解の回数）。直す前の木（版上げの後）から、線路で分けた輪 100 母線・20,000 刻みが 853.5 → 569.4 ms、分けない同じ輪が 677.6 → 420.4 ms、線路のある例 6 件が 4〜19 % 速くなった（Intel Core Ultra 9 285K の 1 コア、31 回の中央値。AMD Ryzen 9 9900X でも、分けた輪で 224〜238 ms、例で 6〜20 % 速くなった）。線路 1 本・1 刻みの `advance`（2 段）は v0.24.1 69 ns、直す前 239 ns、直したあと 114 ns（`time_of_the_elements_of_a_ring`、100 本）。
* **core:** `PartRun::stage` を `#[inline(always)]` にした（#163）。v0.24.1 で、呼ぶ所が増えて刻みのループに展開されなくなり、線路で分けた回路の刻みが約 2 % 遅くなっていた。#161 の直しのあと・3 次の読みの直しの前の木（Intel Core Ultra 9 285K の 1 コア）で、線路で分けた輪 100 母線・20,000 刻みが 857 → 851 ms（31 回ずつの 3 組で −5〜−8 ms。同じ版どうしの幅は ±7 ms）、`gapped_arrester` が 51.1 → 47.1 ms。出力は変わらない。

### 発散の比べ（v0.24.1 → この版、最後の 2 窓 / 4〜8 窓 > 3 か `failed` を数える）

2S-DIRK:

* 無損失の線路 1 本を L と C で挟む（τ/h 1〜40、10 万刻み）: 63 / 2000 → 0。
* 当てはめた 3 相の線路 2・20・50 km、終端の L と C を乱数で: 2 / 450 → 0。
* 刻み 1〜50 µs、L 1〜200 mH、C 1 nF〜10 µF、当てはめた線路 5 本: 17 / 440 → 0。
* 乱数の 3 導体の線路（無損失と、有理の P）: 10 / 300 → 0。
* 遅れが刻みの整数倍に近い（0.05 以内）当てはめた線路: 0 / 500 → 0。
* 線路の端の抵抗を刻みの途中で 1・2・5・14 刻みに 1 回開閉（4 万刻み）: 乱数の線路 18 / 480 → 5、当てはめた線路 0 / 480 → 0、両端で開閉 6 / 480 → 0、送り端と受け端の間に抵抗 5 / 480 → 5。よく開閉する線路は v0.24.1 の読み方になるので、v0.24.1 で発散したものの一部はこの版でも発散する。
* 別に作った比べの回路の集まり（乱数で作った回路。終端・電流源・3 導体・FD・all-pass の P・当てはめた線路 40 本・線路の網と非線形の終端と分け方 3 通り・刻みの途中の開閉 1〜21 刻みごと、直列・端・両端・橋）: 19,820 通りで 144 → 53（同じ集まりを作った側で回し直すと 15,920 通りで 135 → 45、同じ形）。この版で比 > 3 で v0.24.1 で比 ≤ 3 の 2 件のうち、1 件は 1e-16 の丸め。もう 1 件（3 導体、電源と直列のスイッチを 2 刻みごと）は 4 倍長く回すと v0.24.1 も発散する（5.6e3。この版は 1.2e10）。
* ほとんど電流の流れないスイッチを片方か両方の端で 2〜20 刻みごとに開閉（2,700 通り）: v0.24.1 で有界なもので、この版で発散するものは 0。

台形則: 上の別に作った集まりの刻みの途中の開閉（1・5・20 刻みごと、1,080 通り）で、v0.24.1 26 → この版 10。この版の 10 件はどれも毎刻み開閉する回路で、v0.24.1 と同じ値で発散する（最大 3.7e57）。よく開閉する線路は、台形則でも v0.24.1 と同じに発散する。台形則のほかの集まりは、どちらも 0。v0.24.1 で有界なのにこの版で発散するものは、上の全部で見つかっていない。ただし v0.24.1 でも発散する回路が、この版で速く発散することはある（上の 1 件）。

### 結果が変わるモデル

* `bergeron_line` か `frequency_dependent_line` を含むモデル（遅れが刻みの整数倍で、開閉の無いものを除く）。例では 6 件。h/10 の解に対する、列の最大値に対する rms の最大（%、v0.24.1 → この版）: `frequency_dependent_line` 0.0162 → 0.0180、`gapped_arrester` 0.0136 → 0.0135、`ground_wire_line` 0.580 → 0.387、`lightning_waveforms` 0.0000 → 0.0001、`line_areas` 0.0844 → 0.0868、`line_energization` 1.077 → 0.637。v0.24.1 との差は rms 0.0001〜0.76 %、最大 0.002〜2.7 %。
* 端数の遅れで読む波頭は、1 刻みに広がる代わりに 3 刻みに広がり、両側に跳びの 1/16 まで行き過ぎる。
* `frequency_dependent_line` の有理関数の試験（τ が刻みの整数倍、波頭の行を除く）の差は、2S-DIRK で 5.7e-5 → 1.1e-4（刻み 1 µs）。刻みを半分にすると 1/4 になる（2 次）。台形則は 1.6e-4 で変わらない。刻みの中で閉じるスイッチでは 6.1e-5 → 2.3e-4（2S-DIRK）。
* 刻みの途中でほぼ毎刻み開閉する線路の端（PWM のような）では、`frequency_dependent_line` の精度が v0.24.1 より落ちることがある（段ごとの畳み込みのため）。3 導体の線路の受け端の RL 負荷を k 刻みごとに開閉、刻み 1/20 の解との rms（%、v0.24.1 → この版）: 当てはめた 2 km 3 相で k = 1 4.5 → 5.9、k = 2 2.9 → 5.4、k = 5 2.3 → 3.1、k = 20 1.6 → 2.1、k = 100 0.62 → 0.78（1.2〜1.9 倍）。別の当てはめた線路と 3 導体の `bergeron_line` では 0.95〜1.07 倍。
* `"switching": "grid"` で、遅れが刻みの整数倍の線路の先の動作は、2S-DIRK では 1 刻み遅れて行に出る（上の読み方）。
* 計算時間（v0.24.1 → この版、`timing.run_s`、1 コアに固定、31 回の中央値）。2 つの PC で比が違う: 線路で分けた輪 100 母線（`bergeron_line`）・20,000 刻みは、Intel Core Ultra 9 285K（Windows）で 528.8 → 569.4 ms（1.08 倍）、AMD Ryzen 9 9900X（Linux）で 1.17〜1.19 倍。分けない同じ輪は 1.26 倍と 1.32 倍。線路のある例 6 件は 1.02〜1.08 倍と 1.03〜1.11 倍。3 次の読みは 1 回に 4 刻みを足すので、遅れた値を読む分は増える。毎刻み開閉する `frequency_dependent_line`（4 万刻み）は、動作の近くでは取っておいた値を使えないので速くならず、v0.24.1 の 1.10 倍（338.7 → 371.3 ms、Ryzen 9 9900X）。線路の無い計算: `two_level_bridge` と `machine_avr_governor` は差が見えない。直流リンク 200,000 刻みは Core Ultra 9 285K で 1.02 倍（28.8 → 29.4 ms、同じ版どうしの幅 ±0.30 ms）、Ryzen 9 9900X で差が見えない。π 形の輪 100 母線は、Core Ultra 9 285K で変わらず、Ryzen 9 9900X で v0.24.1 の 1.005〜1.016 倍（3 次の読みの直しの前より 1.3〜2.5 % 遅い。線路のコードは通らないので、実行ファイルの中のコードの並びとみているが、確かめていない）。

### 残る限界

* 有理関数の Yc と P の `frequency_dependent_line` が受動な終端の間で有界であることは、証明が無い（P の畳み込みは |P_d| ≤ sup|P| だが、Yc の段の式と合わせた回路の有界は数で確かめた範囲だけ）。
* 遅れが 2 刻みより短い線路は直線で読む（W235）。
* 開閉の近くの読み方（動作のある 4 刻みは両端とも今の読み方、8 回で今の読み方に固定）は、無損失の線路の固有値と比べから決めたもので、証明は無い。よく開閉する線路は v0.24.1 の読み方なので、#161 の発散（L と C の終端の間）はそこでは直らない。

## 0.24.1 (2026-12-09)

t = 0 の行の電圧の跳び（#143）と、電圧依存の負荷の中のコンデンサの同じ丸め（#153）の直し。定常の初期化だけでなく、`"initialization": "none"` の結果も変わる（下）。モデル形式は変わらない。v0.24.0 の例（`examples/` の 41 件と `grid_test/` の機器モデル 3 件）の `validate` の出力と `run` の CSV 104 ファイルは v0.24.0 とバイト単位で同じ（summary の status・warnings・events も同じ）。

### Bug Fixes

* **core:** t = 0 の行を、コンデンサの電流を未知数にした式でもう一度解き、丸めのずれが見えるときだけ差し替える（#143）。t = 0 の行は刻みの 1e-6 の長さで解くので、C/ε と C·v/ε の丸めが、インダクタだけで残りとつながる部分（両極にリアクトルのある直流リンクなど）の、接地に対する電圧になっていた。台形則では後の行も振れた。例: 1500 V・1 mH × 2・1 mF・刻み 10 µs で、0 V の極が −1029 V（今は 1e-13 V 以下）。リアクトル 2 つの間の C の 1,620 通りで、t = 0 の行のずれは電源の電圧の 42 % → 1e-15 以下、W220 は 1,317 → 0 回。負荷を電流源にした 864 通りで、1e-3 を超えてずれるものは 852 → 0。乱数の直流回路 15,037 個で、警告なしに 1e-3 を超えてずれるものは 1,272 → 58 個。
* **core:** `voltage_dependent_load` の中のコンデンサ（Q0 < 0）も同じ式で解く（#153）。中性点を 0.5 H か 1 MΩ で接地した 6.6 kV の負荷の中性点（正しくは 0 V）が、最大 6.5 kV → 3 mV 以下。`three_phase_load` の容量性の負荷も同じ。
* **core:** 同じ丸めによる次のものも直る、または減る: 電解槽スタックと阻止ダイオードの回路の 0.9 V のずれ（警告なし）、軽い負荷の小さな電流の 1 割以上のずれ、高い電圧の横の低い電圧の回路の警告なしのずれ（4,000 個中 34 → 3 個）、1 F 以上のコンデンサと短い刻みで出る偽の W220（試した 1,296 回で 54 → 0 回）、直流リンクの極と接地の間の `nonlinear_resistor` が、誤った電圧で行き来して E205 で止まること（1 つの回路の 84 回で 25 → 0 回）、`ccvs` の出力と並列のコンデンサの t = 0 の行の電流（#146 の 2 例のうち 1 つ。7.1e6 A → 0 A）。

### 結果が変わるモデル

* 上の形のモデルの t = 0 の行。台形則では、その後の行も変わる。誤りを知らせていた W220 は出なくなる。W222 は今までどおり出る。
* **`"initialization": "none"` のモデルも同じに変わる。** 大きなコンデンサとインダクタだけの部分がある回路や、t = 0 でコンデンサに電圧源がつながる回路では、台形則の後の波形が大きく変わることがある。例: 3000 V の電圧源と 4.3 mF が並列の回路で、60 µs 後に 0 V のはずの節点が最大 1545 V → 0.001 V。制御やスイッチが t = 0 の値を読むモデルでは、2S-DIRK でも後の行が変わりうる。
* **#143 の避け方に v0.24.0 が勧めていた「片方の極と接地の間の 1 nF」は、もう要らない。** リアクトル 2 つの間のリンク 1,080 通り（400・1500 V、1 mF〜1 F、100 A〜5 kA、刻み 1〜50 µs、両方の解法、直接接地と 100 kΩ・1 MΩ の接地）は、1 nF なしで、すべて電源の電圧の 1e-3 以内で始まる。**台形則で、100 kΩ や 1 MΩ で接地した大きなリンクに 1 nF を置いたままにすると、下の限界（#157）に当たる。** 10 mF までの 288 通りのうち 17（最大 0.67 %）、30 mF〜1 F の 432 通りのうち 115（最大 4.7 %）で、最初の刻みの電圧が 1e-3 を超えて跳び、W220 は出ない。1 nF を外せば消える。帰路のリアクトルが直接接地につながる回路（360 通りで最大 0.06 %）と 2S-DIRK（1,080 通りで最大 2e-5）では、1 nF があっても 1e-3 を超えない。
* `summary.json` の `factorizations` と `solves` は、すべてのモデルで増える（例では分解が 1〜4 回、解が 2〜16 回）。増えるのは始まりの計算だけで、そのあとの刻みの演算の回数は変わらない。
* 計算時間: 1 刻みだけの計算は、π 形の線路の輪 100 母線で 2.31 → 4.07 ms（モデルを読む時間を除く）。長い計算では、測った 10 回路のうち 4 回路で 1.3〜3.5 % 増えた（残る 6 回路では差が見えない）。うち 2 回路の増えた分は始まりの計算だけでは説明できず、原因はまだ分からない。AMD Ryzen 7 PRO 4750G の 1 コアで、ほかの処理の負荷が約 10 % ある PC での値（docs/performance.md）。

### 残る限界

v0.24.0 の「残る限界」のうち、1 F 以上のコンデンサの偽の W220 は無くなる。#143 の項（t = 0 の行の電圧のずれ）は、既定の 2S-DIRK では、すぐ下の丸めを除いて無くなる。台形則では、小さいコンデンサのある形（#157）が残る。残るもの（詳しくは docs/model.md の「Steady-state initialization」と docs/numerical-method.md の「Start of the run」）:

* 倍精度で持つ状態の丸め。17 kA が流れるループの横の、インダクタだけで接地につながる節点で、t = 0 の行に数 mV。コンデンサと電圧源だけのループで数 µA。大きさは、つながった部分の最大の電圧と電流で決まる。どちらに出るかは部品を書く順による。15,037 個のうち 56 個では、v0.24.0 より離れた量がある（順・解法・行列を変えた最大で比べて v0.24.0 より悪いだけのものは 4 個、3.5 µA 以下）。
* 通常の刻みの丸め（v0.24.0 と同じ）。LC/h² が 1e9 で、接地に対する電圧が回路の最大の電圧の 4e-6。1 F の横で、刻み 1 µs のとき、軽い負荷の数 µA の電流が決まらない。
* **台形則だけ**: 大きな直流リンクの極と接地の間に 1〜100 nF の小さいコンデンサ（Y コンデンサ、ケーブルの静電容量）があり、大きい抵抗やリアクトルで接地した回路を定常から始めると、t = 0 の行は正しく、次の行で接地に対する電圧が跳ぶ（#157、v0.24.0 にもある）。抵抗の接地なら、そのあと、接地の抵抗と小さいコンデンサの時定数で減る。W220 はほとんど出ない。電源の電圧の 1e-3 を超えるものは、リンクが 1・10 mF の 1,296 通りで 7（最大 0.67 %）、30 mF〜10 F の 864 通りで 67（最大 4.0 %）。例: 400 V・10 mF・5 kA・1 nF・接地 1 MΩ・刻み 50 µs で、0 V の極が −2.7 V。既定の 2S-DIRK では出ないので、2S-DIRK を使う。
* 台形則の `"initialization": "none"` で、初期値が電源と食い違うとき（#156。1 kV の電源と並列の 0 V のコンデンサ、電流源と直列の 0 A のインダクタなど）。t = 0 の跳びを吸収した状態の丸めが、警告なしに、1 刻みごとに符号を変えて続く（v0.24.0 と同じ。例: 420 A のところ −40 kA）。2S-DIRK を使うか、初期値を電源に合わせる。
* 高い電圧の回路とコンデンサでつながる低い電圧の回路で、低い側のずれに W220 が出ないことがある。
* 小さい抵抗の無い回路では、大きくずれても W220 が出ないことがある（#155、v0.24.0 と同じ）。例: 400 V・2 kA・放電抵抗 1 MΩ で、329 V まで下がっても出ない。
* `vcvs` の出力と並列のコンデンサの、t = 0 の行の電流（#146。1 つの回路で、部品の順 24 通りのうち 3 通りで 1334 A）。従属電源が 0 V・0 A を読むときの偽の W220（#147。例の 60 回で 50 → 35 回）。#144 と #145 は変わらない。

### Documentation

* **docs:** model（リアクトルの間のコンデンサ、`vcvs`・`ccvs` と並列のコンデンサ、W220 の 2 つの限界、台形則の始まりの 2 つの限界）、numerical-method（Start of the run: 2 つ目の解、差し替えの条件、増える計算、残る丸め）、performance（v0.24.0 との計算時間の比べ）。

### Tests

* **core:** `t0_rounding.rs`（閉じた式のある直流回路 10 種、電流源の負荷と抵抗の無いリンク、`none` の回路、容量性の三相の負荷。部品の順、両方の解法、密と疎、線路で分けた回路）、容量行列の式、線路の境界の項。

## 0.24.0 (2026-12-08)

M13 の段 6: 電圧依存の負荷（#76 の電圧の部分）、大規模計算負荷の例（#59）、同期機の標準のガバナ・励磁系・PSS を作る Python の関数（#77）、独立電源の波形（#110）。モデル形式 `0.17` を足した。`0.1`〜`0.16` の既存モデルはそのまま読める。v0.23.0 の例（`examples/` の 38 件と `grid_test/` の機器モデル 3 件）の `validate` の出力と `run` の CSV 96 ファイルは v0.23.0 とバイト単位で同じ（summary の status・warnings・events も同じ）。

定常の初期化（`"initialization": "steady_state"`、形式 `0.16` 以降）の直流の解で、インダクタを厳密な短絡にした（#139）。v0.23.0 では、インダクタのある回路が E206 で止まることと、**警告なしに誤った電流で始まること**があった。既存モデルのうち、直流の部分にインダクタか従属電源のあるものは、始まりの値が変わることと、新しく止まることがある（下の 2 節）。上の例の直流の部分にはインダクタが無いので、例の結果は変わらない。

### v0.23.0 の定常の初期化の不具合

v0.23.0 で、形式 `0.16` のモデルを `"initialization": "steady_state"` で始めると、次の場合に誤った値で始まり、W220 が出ないことがある。誤った始まりからの過渡が波形に入る。

* **両端の直流電圧がどちらも 0 V のインダクタ**（接地側や帰路のリアクトル、正弦の電源につながるリアクトル）が、ほぼ 0 A で始まる。多くは E206 で止まるか W220 が出るが、誤りでインダクタにかかる電圧がモデルの中の最も高い直流電圧の 1/1000 より小さいと、何も出ない。例: 100 V – 1 Ω – L – 接地の横に 200 kV の直流の回路（正しくは 100 A、0 A で始まる）、1500 V・負荷 10 Ω の帰路で L と 5 mΩ の並列（正しくは 150 A。部品を書く順で E206 になることもある）、100 V – 1 Ω –（L とダイオードの並列）– 接地（正しくは 100 A）。
* **小さい抵抗や閉じたスイッチと並列のインダクタ**の電流が、相対で約 1e-8·V/(Rp·I) ずれる（V は節点の電圧、Rp は並列の抵抗、I は電流）。V/(Rp·I) が 1e6 を超えると 1 % を超える。例: 1500 V・15 A のリアクトルを 0.1 mΩ でバイパスすると 14.85 A。
* **従属電源（`vcvs`・`vccs`・`ccvs`）の出力の側の回路**が、その側に直流の電源が無いとき、インダクタもコンデンサも 0 で始まる（インダクタの無い回路でも起きる。`cccs` は、試した形では E206 で止まる）。例: 50 V を `vcvs` で 2 倍にして 5 Ω – L（正しくは 20 A）、10 A を 3 Ω の `ccvs` で読んで 5 Ω – L（正しくは 6 A）。どちらも 0 A で始まる。
* **インダクタンスの違う並列のインダクタ**が、インダクタンスによらず等分の電流で始まる（#142）。静止から立ち上げた回路が着く値（L₁i₁ = L₂i₂）と違い、W220 は出ず、違う分担のまま続く。例: 100 V から 1 mH と 3 mH の並列を通して 10 Ω（正しくは 7.5 A と 2.5 A、5 A ずつで始まる）。
* **従属電源を通して正弦が来るダイオード**が、1 周期の途中で切り替わるはずの回路でも、切り替わらないものとして始まる。
* 相対で 0.5e-8〜2e-8 だけ違う 2 つの直流電圧源をインダクタだけでつなぐと、定常が無いのに始まる。

見分け方: 始まりの行（t = 0）で、上の形のインダクタの電流（従属電源の側ではコンデンサの電圧も）が手計算の値と合うか、ほぼ 0 でないかを見る。並列のインダクタは、等分になっていないかを見る。避け方（v0.23.0 のまま使うとき）: リアクトルを電圧のある側（電源と負荷の間）に置く、並列の小さい抵抗を外す、並列のインダクタに巻線の抵抗を入れる、または `"initialization": "none"` にして落ち着くまで計算する。E206 で止まったモデルと W220 の出たモデルは、誤りが知らされている。

### Features

* **model, core, web:** 形式 `0.17` に部品 `voltage_dependent_load` を足した（#76 の電圧の部分）: P = P0·p(u)、Q = Q0·q(u) の三相負荷で、指数形（0 定電力・1 定電流・2 定インピーダンス）と ZIP、P0・Q0 は数値か制御の信号（1 刻み遅れ）、`minimum_voltage_pu`（既定 0.7）の下は定インピーダンス。各相は `three_phase_load` と同じ G ∥ L（Q0 < 0 は C）で、値が直近 1 周期の電圧（三相の二乗和の平均）に従う。定常の初期化は、位相の解を電流が合うまで繰り返す。信号 `voltage_pu`・`active_power_mw`・`reactive_power_mvar`。P0・Q0 を信号で与えるときの定常の初期化と周波数掃引の値は `operating_point` に書く（欄ごとに省ける。数値の電力と 1e-6 と 1e-9 MW を超えて違う値は E311、信号なのに値が無ければ W312）。診断 E207（位相の解の反復が収まらない）・E310・E311・W310〜W312。周波数の特性はまだ無い。
* **model, core:** 形式 `0.17` で `voltage_source`・`current_source` の波形に `table`（表、直線でつなぐ）・`ramp`（直線の波頭と波尾）・`double_exponential`・`heidler` を足した（#110）。遅れはなく、`interpolated` では表の点・ランプの角・2 重指数の始まりで刻みを分ける（1 刻みに 10 点を超える表では、波形が動き始める点や鋭い波高点だけで分ける）。`heidler` は T1 < T2 だけを受け付ける（E130）。定常の初期化では t = 0 の値で数え、値が動き始めた時刻で定常との比べを終える。
* **py:** `openkeito.dynamics` を足した（#77）: 同期機の名前と規格の記号の定数から制御ブロックの列を返す `tgov1`・`ieeeg1`（1 軸）・`steam_nonreheat`・`hydro`（どれも AGC の積分を付けられる）、`sexs`・`st1a`・`ac1c`、`pss1a` と、モデルに足して同期機につなぐ `add_controls`。参照値は t = 0 の動作点を保つ値、上下限はワインドアップなし。`<機の名前>_pref_change` と AGC の積分は、4 つのガバナとも定格電力の pu（`hydro` はゲートの pu）。
* **examples:** `data_center.json`（#59: 100 MW と 50 MW を行き来する定電力の負荷が、0.7 pu を 3 ms 下回ると離脱して戻らない）、`load_step.json`（同じ負荷ステップを定電力と定インピーダンスで。周波数の最下点は 0.802 Hz と 0.550 Hz の低下）、`lightning_waveforms.json`（30 kA の雷撃を 4 つの波形で）。

### Bug Fixes

* **core:** 直流の解で、インダクタを「大きなコンダクタンス」で近似して反復で調整するのをやめ、電流を未知数にして両端の電圧を 0 とする厳密な短絡にした（#139）。両端 0 V のインダクタ、ダイオードや非線形抵抗の隣、帰路、小さい抵抗と並列、直列のインダクタの間の節点（t = 0 の行の電圧の跳び）、変換器の直流側のリアクトルが、部品を書く順によらず、閉じた式と 1e-11 以内で始まる。線形の解には、残差を 2 倍の精度で取る反復改良を入れ、丸めで決まらない式は E206 で止める。
* **core:** インダクタと直流電圧源だけのループは、電圧の和が 0 でなければ定常が無いので、解く前に見つけて、ループの部品の名前つきの E206 で止める。和が 0 のループとインダクタだけのループ（並列など）の分担は、ループの磁束鎖交数が 0 になる値にした（並列なら L₁i₁ = L₂i₂。静止から立ち上げた回路が着く値）。**v0.23.0 では並列のインダクタは等分だったので、インダクタンスの違う並列の始まりの電流が変わる。**
* **core:** W220 の直流の比を、つながった節点の集まりごとに取り、最大の比で判定する。v0.23.0 では全体で 1 つの最大値が分母だったので、離れた回路に高い直流電圧があると、低い電圧の回路の警告が出なかった。分母には正弦の振幅も入れた。スナバの中点のようにコンデンサだけでつながる節点は 0 V なので、分母は、コンデンサでつながる集まりの最大の 1e-2 を下限にした（下限が無いと、丸めだけで W220 が出る）。ダイオードの状態の許容も集まりごとにした。
* **core:** 変換器が阻止ダイオードの後ろにあると、直流電源の抵抗が大きいとき（12.5 kV・1.5 MW で 5 Ω 以上）に E206 で止まっていた。収まらなければ、導通したダイオードからもう一度始める。
* **model, core:** 従属電源が直流のある回路を読むとき、出力の側も直流の部分に入れた（#141）。制御される側が 0 から始まる不具合が直る。直流の来ない回路（変圧器の先の電流など）を読むときは、読む側を 0 V・0 A と置く。今までは E206 になることがあった。

### 始まりの電流が変わるモデル

* インダクタンスの違う並列のインダクタ、インダクタだけのループ、打ち消し合う直流電圧源とインダクタのループ: インダクタンスによらない分担（並列なら等分）から、ループの磁束鎖交数が 0 になる分担（並列なら L₁i₁ = L₂i₂）に変わる。巻線の抵抗を書いたモデルは、抵抗で分担が決まるので変わらない。
* 上の「v0.23.0 の定常の初期化の不具合」に当たるモデルは、正しい値で始まるようになるか、止まる。

### 新しく止まるモデル

v0.23.0 で始まったモデルのうち、次のものは止まる。**正しく動いていたモデルも含む。** 避け方は `"initialization": "none"`。

* **E184**: 従属電源が直流のある回路を読み、その出力の側に直流のモデルの無い部品（変圧器、`nonlinear_inductor` など）がある。読む値の直流分がコンデンサで切れて 0 V でも止まる（v0.23.0 は正しく始まることがあった）。
* **E206**: インダクタと `vcvs`・`ccvs` の出力だけで、抵抗の無いループができる。利得 1 の `vcvs` の入力と出力をインダクタでつなぐような、定常のある回路でも止まる（v0.23.0 は正しく始まることがあった）。巻線の抵抗を入れれば始まる。
* **E206**: `vccs`・`cccs` の出力が、コンデンサだけでつながる節点（積分器など）に入る。読む値の直流分が 0 でも止まる（v0.23.0 は正しく始まることがあった）。
* **E206**: `vcvs`・`ccvs` の出力の側の回路が、コンデンサだけで残りとつながる（Y コンデンサ付きの絶縁した出力など）。v0.23.0 は、E206 で止まらないときは、読む値の直流分が 0 なら正しく、0 でなければ誤って始まった。その回路と接地の間に 1 MΩ を入れれば始まる。
* **E206**: 従属電源を通して正弦が来るダイオードが、1 周期ずっと阻止のままではない。途中で切り替わるもの（v0.23.0 の始まりは誤り）だけでなく、**導通したままのもの（v0.23.0 は、正弦が小さければ正しく始まった）も止まる**。例: 24 V – ダイオード – 100 Ω の電源に、`ccvs` で測った 0.1 V の正弦が 1 kΩ を通して届く。平衡した三相の中性点の電流を読むと、故障電流ほどの大きさでは、丸めを正弦と見て止まることもある。1 周期ずっと阻止のままなら始まる。
* **E206**: インダクタと直流電圧源だけのループに、打ち消さない電圧がある（v0.23.0 の始まりは誤り）。

### 残る限界

直流の部分の定常の初期化に残る。詳しくは docs/model.md の「Steady-state initialization」。

* インダクタだけで残りとつながる部分にコンデンサがあると（両極にリアクトルのある直流リンクなど）、t = 0 の行の電圧が、電源の電圧の約 1e-4·LC/h²（最大 42 %）ずれる。LC/h² が約 10 以下では W220 が出ず、軽い負荷の小さな電流が 1 割以上ずれることがある（#143）。片方の極と接地の間に 1 nF を置くと消える。
* 高い電圧の回路とコンデンサでつながる低い電圧の回路では、低い側の数 % のずれに W220 が出ないことがある（しきい値は高い側の電圧の 1e-5 倍。500 kV と 48 V なら 10 %）。
* 従属電源が直流分 0 V・0 A を読むと、結果は正しいのに、出力の側で W220 が出ることがある（#147）。1 F 以上のコンデンサと短い刻みでも、まれに出る。
* `vcvs`・`ccvs` の出力と並列のコンデンサに、t = 0 の行だけ大きな電流が出ることがある。`ccvs` では、W220 も W222 も出ない例がある（#146）。
* インダクタと従属電源の出力だけのループが、まれに任意の分担で警告なしに始まる（#144）。
* コンデンサと開いたスイッチでしかつながらない部分があると、定常があっても E206 で止まる（#145、v0.23.0 もほとんどの場合に同じ）。

### Documentation

* **docs:** model（直流の部分のインダクタ: 定常の無いループ、ループの分担、大きなコンデンサが両極のリアクトルの間にあるときの t = 0 の行、従属電源、W220 の分母、残る限界）、numerical-method（厳密な短絡、ループの式、従属電源、反復改良、収束と比べ）、capabilities。
* **docs:** model（Source waveforms、Voltage-dependent load の 2 節、形式 `0.17`、E207・E310・E311・W310〜W312）、numerical-method（Voltage-dependent loads: 瞬時の電圧で解かない理由、刻みの中の扱い、位相の解の繰り返し）、python（Machine controls: 各モデルの式、記号、出典、確かめた数字）、capabilities、README。IEEE Std 421.5（ST1A・PSS1A・AC1C は公開のブロック図と比べた）、Heidler の式、IEC 62305-1 の定数（2006 年版を引いた二次資料の値）は、原典の本文で確かめていないと注記した。

### Tests

* **core:** `tests/dc_inductors.rs`（18 件。部品の順を入れ替え、密と疎の両方で）、`tests/dc_initialization.rs` に変換器の直流側の 3 件、`linalg.rs` に反復改良の 4 件。
* **core:** `tests/voltage_dependent_load.rs`（20 件）、`tests/source_waveforms.rs`（8 件）、`element::loads` の単体 2 件。
* **py:** `python/tests/test_dynamics.py`（80 件）。

## 0.23.0 (2026-12-06)

M13 の段 2〜5: 線路で分けた部分ごとにスイッチの動作のある刻みを解く #51 の逐次版、2 レベル三相ブリッジ（#50）、遮断器の信号での開閉・電圧零点の投入・三相の遮断器と 2 入力の表（#82・#88・#87・#129）、定常の初期化の直流の部分と電解槽スタック（#79・#80）、系統追従の変換器の FRT（#84）。モデル形式 `0.16` を足した。`0.1`〜`0.15` の既存モデルはそのまま読め、新しい欄を書かなければ動きは変えていない。ただし線路で部分に分かれ、スイッチの動作のある刻みを持つモデルは、その刻みを部分ごとに解くので打ち切りの誤差の桁で変わる。v0.22.0 の例（`examples/` の 33 件と `grid_test/` の機器モデル 3 件）の `validate` の出力は v0.22.0 と同じ（版の行を除く）で、`run` の CSV 83 ファイルのうち 81 は v0.22.0 とバイト単位で同じ。変わるのは `line_areas.json` の `result.csv`・`events.csv` の 2 つ（列の最大に対して最大 1.3e-6、イベントの時刻は同じ）で、環境変数 `OPENKEITO_WHOLE_SWITCHING` を立てて全体で解けば v0.22.0 とバイト単位で同じ。

### Features

* **core:** スイッチの動作のある刻み（格子点の開閉・故障・ゲート・解と矛盾するダイオード）と `interpolated` で刻みを分ける瞬時を、線路で分けた部分ごとに、それぞれ自分の動作と瞬時だけで解く（#51 の逐次版。スレッドはまだ使わない）。何も起きない部分は動作のない刻みと同じ形で解く。`bergeron_line` の履歴を端ごとの時刻列に分け、伝搬時間が刻みより長い線路は刻みの中で両端の刻みの始め以前だけを読むので、近似は足さず、部分の順とスレッド数によらず行・イベント・回数はビット一致。伝搬時間がちょうど 1 刻みの線路、`frequency_dependent_line`、2 つの部分にまたがる線路の端、刻みの中で状態を変えるブロック（`flip_flop`・`hysteresis`、`count_from` `"instant"` の `timer`）があるときは今までどおり全体で解く。`summary.json` に `solver.switching_by_parts`・`solver.switching_whole_reason`・`solver.steps_with_actions`・`timing.action_steps_s`。比べるための環境変数 `OPENKEITO_WHOLE_SWITCHING`。同じ瞬時のイベントは、格子点で自分で動く要素、制御を読む要素、ダイオードの順に、それぞれモデルの順に並べる（分けない実行と同じ）。1 スレッドの時間の比（全体 / 部分ごと）はインバータ 8 台の `interpolated` `every_line` で 1.96（10 µs）・2.09（20 µs）、`auto`・`grid`・1000 母線の輪・IEEE 39 母線で 0.69〜1.36（`docs/performance.md`）。比が 1 より小さいのは 0.22.0 より遅いことで、部分が多く小さい `every_line` では遅くなる（1000 母線の輪 0.69、IEEE 39 母線 0.77。`auto` の IEEE 39 母線は 0.96）。並列化と #52 は M14 に回した。
* **model, core, web:** 形式 `0.16` に部品 `two_level_bridge` を足した（#50）: 2 レベル三相ブリッジを `controlled_switch` 6 個と逆並列の `diode` 6 個（`<名前>.<upper_switch|upper_diode|lower_switch|lower_diode>.<相>`）に展開し、任意の `lower_gates` と `dead_time_s`（下アームの補とデッドタイムのブロックを足す）、素子の抵抗。手で書いた 12 素子とブロックの回路と `result.csv`・`events.csv` がバイト一致する。デッドタイムは `timer` の `count_from` `"instant"` で、`interpolated` では刻みの中でゲートが変わった瞬時から数える（例で切りから入りまで 2 µs に 1e-12 s 以内。`grid` では ⌈T_d/h⌉·h に切り上がる）。web に記号。
* **model, core:** 形式 `0.16` の制御ブロック `table_2d`（#87）: 格子 `x`・`y` の上の値 `z` の双線形の補間で、範囲の外は各入力を格子の端で止める。`y` が 1 点の表はその行の `piecewise_linear` とビット一致。格子・行・値の誤りは E242。
* **model, core:** 形式 `0.16` で `switch` に `command`（制御の信号、0.5 以上で閉の指令。`interpolated` では刻みの中の瞬時で読む）と `close_at_voltage_zero`（閉の指令のあと接点の電圧の零点で閉じる）を足し、相ごとの `switch` に展開する部品 `three_phase_switch` を足した（#82・#88）。`command` と時刻の指令は一緒に書けない（新しい E270）。信号の指令と時刻の指令は `result.csv`・`events.csv` でバイト一致、R-L の電流零点で開く時刻は閉じた式と 1 µs の刻みで 3.6e-12 s、L-C の電圧零点の投入は零点と 1e-9 s 以内で、頂点近くの投入との突入の比は 4.19。
* **model, core:** 形式 `0.16` で `timer` に `count_from`（`"grid"` 既定 / `"instant"`）を足した（#129）: `"instant"` は、`interpolated` で解がゲートの信号で素子を開閉した刻みの中の瞬時から遅れを数える。書かない `timer` は今までどおり格子点から数える。
* **core:** 形式 `0.16` のモデルの定常の初期化を、位相の解と直流の解（ω = 0）の和にした（#79）: 直流の励振（dc の電源、`step` の before、変換器の `dc_nodes`、`electrolyzer_stack`）を持つ節点の集まりの動作点を、区分線形の非線形抵抗・ダイオード・変換器の定電力（Newton、根が 2 つなら高いほう）を 50 回まで反復して解く。収まらないとき、直流の電流が C だけの節点に流れ込むときは新しい E206、直流のモデルの無い部品は新しい E184、正弦と同じ集まりの非線形抵抗は新しい W186、解いた V_dc で変換器の源が届かなければ W293。W220 は直流の節点を直流の値と比べ、summary に `max_dc_voltage_deviation_v`・`relative_dc_voltage_deviation`。`0.15` 以前は今のまま（E180・E182・W294）。
* **model, core, web:** 形式 `0.16` に部品 `electrolyzer_stack` を足した（#80）: 直列のセルのスタックで、セルの電圧は電流密度と温度の経験式（Ulleberg 2003 の形）、二重層の C、ファラデー効率。活性化の過電圧は枝電流を未知数にした素子で表を作らずに解き、信号 `<名前>.i`・`.v`・`.p`・`.h2_mol_per_s` を出す。
* **py:** `openkeito.electrolyzer` を足した（#80）: `stack_voltage`・`stack_current`・`stack_power`・`hydrogen_mol_per_s` と、電力の指令を直流の電圧の指令にする `piecewise_linear` の点 `power_to_voltage_table`。
* **model, core:** 形式 `0.16` で `grid_following_converter` に FRT の口を足した（#84）: `block`（0.5 以上でブロック）と `blocked_behavior`（`"diodes"`: `dc_nodes` へのダイオード 6 個、`"open"`: 各相を電流零点で開く）、`priority` と `current_limit_pu` に信号、PLL の凍結 `pll_freeze_voltage_pu`・`pll_release_voltage_pu`（解除は 1 周期続けて解除の値を上回ったとき）。凍結中は積分の分の周波数 ω0 + I を保ち、角はその周波数で進む。一般のブロックに `dq_limiter` の `priority_signal` と信号の `maximum`、`pi_dq` と `pll` の `hold`。`priority` を書いたときに `active`・`reactive` という名前のブロックと紛れるもの、書き方の違う固定の優先度は新しい E292。ダイオードのブロックは手で書いたダイオードと 8e-7、6 パルスの式と 0.8 %。
* **examples:** `two_level_bridge.json`（正弦 PWM、デッドタイム 2 µs、LC フィルタ。V(out.a) の基本波 269.0 V）、`breaker_reclose.json`（過電流の継電器を `timer`・`flip_flop` で組み、`three_phase_switch` を信号で開き、故障が消えたあと再閉路）、`capacitor_bank_sync.json`（同じコンデンサバンクを電圧零点の投入と一斉投入で。最大 318 A 対 889・951 A）、`electrolyzer.json`（整流器の後ろの電解槽スタックが `exclude` なしで W185 なしに定常から始まり、0.5 s の段までは直流電圧が 6 mV 以内。そのあとの W220 1.32e-2 は意図した +10 V の段による）、`frt.json`（系統追従の変換器のブロックと PLL の凍結）。例は 38 件。web の例の一覧も 38 件、記号（`three_phase_switch` は接点に「3」、`table_2d` は z(x,y)）と三相スイッチの相ごとの状態。

形式 `0.16` は公開していなかったので、開発の途中の変更（`two_level_bridge` のデッドタイムを格子点から数えていた形〔例の V(out.a) の基本波 257.2 V〕、`pll` の `hold` が凍結の直前の ω0 + Kp·e + I を保っていた形〔整流器の 2 相短絡（60 Hz、0.5/0.6 pu）で 47.209 Hz、直流電圧の最小 1552.8 V。直して 58.369 Hz・2673.6 V、`frt.json` の周波数の差は最大 0.44 mHz〕）は公開した版のモデルには関わらない。

### Bug Fixes

* **cli:** `topology` の端子と回路の比べで、`dc_nodes` のある変換器の相電圧を最初の 2 端子と比べ、相でない接尾辞の素子の電圧（`U(VSC.upper_switch.a)` など）を端子の数より先に飛ばすようにした。
* **py:** `convert` と `transition` が信号の `current_limit_pu`（形式 `0.16`）で落ちていた。数でなければ判定を飛ばす。

### Documentation

* **docs:** model（`two_level_bridge`、Breakers の節、`table_2d`、`timer.count_from`、直流の部分の定常の初期化、`electrolyzer_stack`、FRT、部分ごとに解く刻みと summary の欄、E184・E206・E270・E292・W186、古い版で既定の値を書いても E102 にしないこと）、numerical-method（部分ごとに解く刻み、電圧零点の事象、`count_from`、直流の解）、performance（部分ごとに解く刻みの 1 スレッドの時間の比。静かな機械の P コア 1 つで 5 回の中央値と比の幅。全体で解く形は 0.22.0 と行がビット一致し、時間は 2 % 以内）、capabilities、README（形式 `0.16`、例 38 件）、web/README、AGENTS。
* **scripts:** `scripts/switching_by_parts.py`（部分ごと・全体・`off`・古い版を交互に流して時間の比を出す）と `benchmark.rs` の `switching_by_parts_per_step`。

### Tests

* **cli, core, model:** `tests/bridge.rs`（手で書いた 12 素子とバイト一致、`grid`・`interpolated` × デッドタイム 4 通り × 下アームの指定の有無の 16 通りと、線路で 2 部分に分けた回路の 8 通り）、`tests/breaker.rs`、`tests/dc_initialization.rs`、`tests/electrolyzer.rs`（電圧のステップと整流器の後ろの深い事故で活性化の Newton が 1 段で最大 6 回）、`tests/frt.rs`、`tests/partition.rs` の部分ごとに解く刻み（1・2・3・8 スレッドでビット一致、同じ瞬時のイベントの順）、`table_2d`・`timer.count_from`・新しい診断の単体試験。`partition.rs` の発電機と避雷器の 2 部分の試験の、部分ごとに解いたときの許容を、全体で解いたときと同じ 1e-9 にした（同じ刻みを解き、Windows で 2.8e-13、Linux で 1.7e-12 だった）。
* **py:** `python/tests/test_electrolyzer.py`、信号の `current_limit_pu` の変換。時間領域の不安定の判定を、極限周期の振れの比が 1 の上下に揺れても変わらないようにした（v0.22.0 の公開版の CI の Linux で落ちた試験。公開版には v0.22.0 で入れてある）。
* **web:** 相ごとの開閉と同期投入の順の試験。

## 0.22.0 (2026-12-03)

M13 の段 1（#56 の、変換器と制御を含むインピーダンスを時間領域の摂動で測る道具）。Python だけの変更で、モデル形式は `0.15` のまま、Rust のコードと既存の例は変えていない。v0.21.1 の例（`examples/` の 33 件と `grid_test/` の機器モデル 2 件）の `validate` の出力 35 と `run` の CSV 81 ファイルは v0.21.1 とバイト単位で同じ（summary の status・warnings・events も同じ）。

### Features

* **py:** `openkeito.impedance` を足した。機器（名前で指す部品）を母線から外して相ごとの電源でつなぎ直し、回転座標の d 軸・q 軸に小さな正弦の摂動（既定は直列の電圧、母線の電圧の 1 %。`injection="current"` で母線への電流）を入れて、周波数ごとに 2 回（d と q）走らせ、窓の DFT から機器の dq アドミタンス行列と網の dq インピーダンス行列を出す。正相・逆相のインピーダンス（Z1・Z2、`scan.csv` に近い列の `impedance.csv`）、dq 行列の `impedance_dq.csv`、設定の `impedance.json` と図（matplotlib があれば。pyplot を使わず描くのでプロセスのバックエンドは変えない）。摂動のない 1 回（`baseline`、既定で入れる）を摂動のある走らせ方から相ごとに引いてから DFT をとるので、定常の状態が測る周波数に持つもの（スイッチングする変換器の高調波、不平衡の逆相）を応答と取り違えない。窓の前半と後半から出したアドミタンスの差（`drift`）が `steady_tolerance`（既定 0.05）を超えると、定常に入っていない（settle が短い、`tones_per_run` に対して振幅が大きい、機器が網の上で安定でない）と `ImpedanceWarning` で知らせる。機器の部品の制御が使う母線の計測だけを機器の側に移し、網の側の制御の計測は母線に残す。1 回に複数の周波数を入れられ（Schroeder の位相、2 次・3 次の相互変調（3f_a、2f_a ± f_b、f_a ± f_b ± f_c を含む）が同じ組の周波数に乗らない組分け）、走らせるのは `run_batch` で並列（jobs によらずビット一致）。`generalized_nyquist`（det(I + Z_grid Y_device) の右半面の零点の数と −1 からの余裕。偏角の隣どうしの差が 3π/4 を超えるか、π/2 を超えてその 2 点の弦が |det| の中央値より原点の近くを通るとき（段の 2 つの周波数を書く。原点から遠い大きな段、たとえば GFM の 48 Hz 付近の弱く減衰した極の段は疑わない）と、最初の周波数で実軸から π/4 より離れるときは `ImpedanceWarning`）、`rl_dq`、`stability_frequencies`、`frequency_grid` も。
* **py:** 要件ファイルに摂動の種類 `impedance`（走らせる場合ではなく、機器を 1 度、短絡比 max(10, ファイルの最大の比) の強い系統の後ろで測って、短絡比ごとに系統の等価の Z で判定。比の並べ方によらない。測った走らせ方が定常に入っていなければその場合を不合格に）と指標 `nyquist_encirclements`・`nyquist_margin` を足した。例 `examples/grid_test/impedance_requirements.json`（PLL 80 Hz の変換器 `converter_fast_pll_device.json`、短絡比 3〜1.5）で、インピーダンスの判定と時間領域の走らせ方がどちらも 1.7 以上で安定、1.6 以下で振動。

### Documentation

* **docs:** numerical-method に「Impedance by perturbation」（摂動と 2 回の走らせ方、正相・逆相への変換、窓、組分け、一般化ナイキスト、刻み・振幅・入れ方の誤差、線形化モデル、確かめた数字、出典 11 件（出版社と Purdue の図書館の記録と照合して DOI・URL を足した。Harnefors の M₊・M₋ の式と Francis ほかの 2 つの独立な注入は論文の本文で確かめていないと注記）。前提（平衡の機器、定常、測る周波数に定常の成分がないか摂動のない 1 回を引く）も書いた。`drift` の下限が 1 回の本数と振幅で上がること（`stability_frequencies`、短絡比 5 の後ろで、8 本・0.35 % で GFL 1.28e-2・GFM 1.08e-2、8 本・1 % の GFL で 3.7e-2、1 本ずつなら 1e-3 以下。弱く減衰した極を持つ GFM は短絡比 10 の後ろで 8 本・0.35 % で 9.8e-2（0.1 % で 6.8e-3、settle を 2 s にしても変わらない）。閾値は 0.05 のまま）も書いた）、python に使い方と要件ファイルの追加、model の周波数スキャンからの案内、capabilities、README、AGENTS。

### Tests

* **py:** `python/tests/test_impedance.py`（25 件）と線形化モデル `python/tests/linear_models.py`。受動の R-L ∥ C は周波数スキャンと 10 Hz〜2 kHz で 6.6e-4（10 µs）、GFL（既定の定数）は線形化モデルと 10 Hz〜1 kHz（45〜55 Hz を除く）で 3.5e-4・0.010°（10 µs）、0.91 %・0.077°（50 µs）、GFM（垂下）は 9.6e-4。振幅を半分にした差は 9.8e-4（49 Hz の Z1。45〜55 Hz の Z1 を除けば複素の比で 1.4e-4）、1 回に 8 本ずつ 1 % で線形化モデルと 0.13 %（`frequency_grid(10, 1000, 30)` の Z1・Z2）。PLL 80 Hz の変換器の不安定になる短絡比は、測ったアドミタンスから 1.626、時間領域で 1.625〜1.627。LC フィルタつき GFM の値を記録。負相 50 A を出す R-L ∥ C で、摂動のない 1 回を引けば 50 Hz の Z2 が R-L ∥ C と 1e-5 以内（引かなければ 125 % 違う）。PLL 80 Hz の変換器を短絡比 1.5 の後ろで測ると `ImpedanceWarning`（5 の後ろでは drift 0.01 未満）。要件ファイルの比を並べ替えても判定は同じ。電流の注入はインダクタンスだけが支える母線では変換器を 1 kHz で 17 % 見誤る（刻みによらない。5 µF のコンデンサがあれば 0.3 % で一致）ことも確かめた。一般化ナイキストの段の警告は、線形化した GFM の短絡比 1〜10（48→49 Hz で 1.66〜1.89 rad、原点から遠い）では出ず、PLL 80 Hz の変換器の臨界の近く（1.625〜1.63、106→107 Hz で原点から 0.003 以内）では段の周波数を書いて出る。

## 0.21.1 (2026-12-02)

v0.21.0 の直列ギャップ付き避雷器（#108）の放電のあとの後退オイラーの延長の不具合の直し。モデル形式は `0.15` のまま。v0.21.0 の例（`examples/` の 33 件と `grid_test/` の機器モデル 2 件）の `validate` の出力 35 と `run` の CSV 81 ファイルは v0.21.0 とバイト単位で同じ（summary の status・warnings・events も同じ）。

### Bug Fixes

* **core:** 放電のあとの後退オイラーの延長に上限がなく、0 へ減衰する放電（電圧を支える源がない）で下位あふれまで続いていたのを直した。電圧が 1 刻みで同じ割合ずつ下がるので、C/g が刻みのおよそ 2.2 倍より小さいと「その刻みで 1/3 より多く下がった」が毎刻み成り立ち、回路全体が 1 次の後退オイラーのままになっていた（つながっていない LC（1 mH・1 µF・100 V）の 20 ms 後の振幅が、0.1 S の特性に並べた 1100 V の 40・100・200・400 nF（刻み 2 µs）で 74.1・58.2・39.7・18.8 V（400 nF は 2S-DIRK。台形則は延ばさず 99.9 V）、線形 1 Ω に並べた 1 µF（刻み 1 µs）で 79.3 V。放電がなければ 99.94〜100.0 V）。延長を最初の 1 刻みのあと 8 回までとし、上限に達したギャップを新しい警告 `W263` で知らせる。ギャップの電圧が放電開始の電圧の 1e-6 を下回ったときも延長を終える。同じ回路で LC の振幅は 99.0〜99.8 V（`W263` は 200・400 nF と 1 Ω・1 µF）
* **core:** 延長の判定に使うギャップの電圧を、格子点の動作のあとの試しの解（状態を決める後退オイラーの 1 刻みの解で、方法によって違う）から、格子点の動作の前の解（刻みの終わりの解）に変え、最初の判定は放電開始の電圧からにした。t = 0 の放電では最初の比較が試しの解とで（400 nF・1100 V・源なしで、台形則は延ばさず、2S-DIRK は最後まで）、t > 0 の格子点の放電と延長のあいだの格子点の動作（源の切り替えなど）ではそのあとの比較も試しの解とで、方法によって延長が変わっていた（格子の切り替えで 400 nF を 22 µs に放電させ同じ格子点で電流源を切ると、最初の比較が方法によって違う試しの解とで、台形則は延ばさず、2S-DIRK は上限まで延びて `W263`。1 刻みあとで切ると、比較の起点が放電の試しの解（台形則で 134 V・2S-DIRK で 157 V）で、両方法とも 1 回延ばしただけで止まった）。いまはどちらも上限まで延び、放電のあとの後退オイラーの 9 刻みの行が両方法で 1e-7 V 以内で同じ
* 試験: 0 へ減衰する放電の横の LC の振幅が 99 V より大きく、延長が上限か 1e-6 の下限で終わる（C/g 0.4〜8 µs、両方法。`W263` の有無も確かめる）。前回の再現回路（直流の電流源で 40 nF・0.1 A と 10 nF・0.01 A、刻みの中の 20 位置、格子と刻みの中、両方法の 160 通り）で誤った消弧は 0 のまま、延長は格子で 3 回、刻みの中で 2〜3 回（後退オイラーは格子で 4 刻み、刻みの中で残りと 3〜4 刻み）。格子の切り替えで t > 0 の格子点に放電させ、その格子点か 1 刻みあとで電流源を切る回路で、両方法とも `W263` が出て、放電のあとの後退オイラーの 9 刻みの行が 1e-7 V 以内で同じ。0 へ減衰する放電で消弧がないことも確かめる（[crates/openkeito-core/tests/gapped_arrester.rs](crates/openkeito-core/tests/gapped_arrester.rs)）

### Documentation

* `docs/numerical-method.md` の直列ギャップ付き避雷器の節に延長の上限・下限と `W263`、判定に使う電圧（格子点の動作の前の解、最初は放電開始の電圧）、数字を足し、刻みの中の放電の後退オイラーを「残りと 3〜4 刻み」に直した。`docs/model.md` の `sparkover_voltage_v` の説明と診断の表に `W263`。`docs/capabilities.md` の延長の説明を「1/3 より多く、8 刻みまで（`W263`）」に直した。`W263` の hint の刻みの目安を C/(3g)（延長の境目はおよそ C/(2.2g)）にした

## 0.21.0 (2026-12-02)

M12 の段 5（#60 の周波数依存の線路を N 導体に広げた）と段 6（#108 直列ギャップ付き避雷器、#109 周波数特性のインピーダンスの RL の梯子）。モデル形式 `0.15` を足した。`0.1`〜`0.14` の既存モデルはそのまま読め、既定の動きは変えていない。

### Features

* **model, core:** 形式 `0.15` に部品 `frequency_dependent_line` を足した（#60）: 三相（`buses`）か 1〜12 導体（`nodes`）の線路で、一定の実の変換行列 W のモード（J. Marti 1982）ごとに、特性アドミタンス Yc(s) と遅れ τ を外した伝搬の関数 P(s) = A(s)e^{sτ} を当てはめた有理関数（極・留数、複素の対は `[re, im]`）で持つ（Gustavsen・Semlyen 1998）。Yc はソルバーの段の式で解く状態（コンダクタンスは段の係数だけで決まる）、P は再帰的な畳み込み（Semlyen・Dabuleanu 1975、区間で直線の厳密な指数）、遅れは `bergeron_line` の履歴（補間・開閉の前後の 2 つの値・定常の正弦）を使い回す。開閉で f が跳ぶときは、動作の直後の f をあとの 2 つの解から直線で戻して直後の区間を積分し直し、動作の直後の g はその f と動作の時刻の P の状態から厳密に出す（g を直線で戻すと P の速い極による曲がりを外し、波頭が着く行で 9.5e-3、台形則で 1.6e-2 ずれる）。端の素子 2 つとつなぎの素子に分け、`bergeron_line` と同じく線路で回路を分けて並列に解ける。定常の初期化と周波数スキャンは当てはめた関数の 2 端子対。記録の `fit`（当てはめの条件と誤差、一定の変換行列の近似の大きさ `transform_error`）は `summary.json` の `frequency_dependent_lines` に写す。新しい診断 `E233`（極と留数、変換行列、モードの数、段の係数と、`"switching": "interpolated"` で刻みを分けた部分の段の係数の範囲（10 倍に 20 点）でのコンダクタンス）、`W232`（記録の誤差が 1e-3 超）、`W233`（受動性の必要条件の破れ: Re Yc ≤ 0 か |A| > 1。十分条件ではない）、`W234`（台形則で Yc の極が 2/刻みより速い）。`E230` を共用。試験: 損失なしで `bergeron_line`（抵抗なし）と 2e-14 以内（1・3・4 導体、2S-DIRK・台形則、定常の初期化の有無、刻みの整数倍とそうでない遅れ、刻みの中で閉じるスイッチ、部分に分けた解き方）、有理関数の 1 導体の線路が周波数領域の解と全行で、τ が刻みの整数倍で 5.7e-5・1.4e-5・3.6e-6（刻み 1・0.5・0.25 µs、2S-DIRK。台形則で 1.6e-4・4.1e-5・1.0e-5。波頭が行に着く行は参照の窓の丸めで 4.3e-4）、そうでないとき 4.0e-3・5.4e-4・2.3e-4（台形則で 6.6e-3・2.1e-3・3.5e-4）、刻みの中で閉じるスイッチで 6.1e-5（台形則で 2.8e-4）、定常の解が 2 端子対と 1e-12・そこから走らせて 2.23e-8 以内、部分に分けてもスレッド数を変えてもビット一致（[crates/openkeito-core/tests/fd_line.rs](crates/openkeito-core/tests/fd_line.rs)）
* **py:** `openkeito.line_constants.fit_line`・`fit_frequencies` と `openkeito.rational`（vector fitting、Gustavsen・Semlyen 1999）を足した（#60）: `frequency_table` の表（か自分の周波数・Z・Y の配列）から、L·C のモード（既定 10 kHz）の一定の変換行列で各モードの Yc と P を当てはめ、誤差（Yc は相対、A は絶対）が 1e-3 以下になる最小の極の数（上限 30）を選ぶ。遅れ τ は最高周波数の位相遅れより下で誤差が最小になるものを探す。基本周波数（既定 50 Hz）の点に重み（既定 100）を置き、50 Hz の誤差を 1e-6 未満にする（重みなしは 1e-5〜3e-4。帯域の最大の誤差は 10 % 未満しか変わらない）。届かないときと受動でないときは警告。`component()` が JSON を書く。試験: 既知の有理関数の極を 1e-10 で戻す、1 導体・非転位の 3 導体・架空地線つき 4 導体・架空地線を消去した 3 導体（50 km、100 Ω·m）がどれも 16 極以下で 1e-3 以内（表の点の間の 40 点/10 倍でも 2e-3 以内）・Re Yc > 0 と |A| < 1（受動性の必要条件）・50 Hz で 1e-6 以内（4.6e-9〜4.9e-7）、損失なしの表が極なしの定数と遅れ（1e-12）。時間領域: 電源 100 Ω・2 mH で 1 導体に投入した受電端の電圧が、同じ一定の変換行列での周波数領域の解（当てはめなし）と到達後 1 ms で 8.4e-4（1 導体）、5.6e-3〜6.2e-3（3・4 導体）以内（刻み 1 µs。#60 の条件は 1 %）。位相領域の厳密な解との差（一定の変換行列の近似）は 3 導体で 3.4 %（`transform_error` 0.049、架空地線を消去して 0.048）、架空地線を 4 番目の導体に残すと 12.6 %（[python/tests/test_fd_line.py](python/tests/test_fd_line.py)）
* **examples:** `frequency_dependent_line.json`: 立ち上がり約 1 µs の波を、架空地線を消去した非転位の三相 50 km の周波数依存の線路と、同じ線路の 50 Hz の定数の `bergeron_line` に入れる。周波数依存の線路は約 3 µs 早く着き、波頭が丸く減衰が大きい（受電端の a 相 1.65 V と 1.78 V）
* **model, core:** 形式 `0.15` で `nonlinear_resistor` に `sparkover_voltage_v` を足した（#108）: 直列ギャップ付き避雷器。ギャップは |v| が放電開始の電圧に達するまで開放（電流なし）で、達すると瞬時に放電し、そのあとは抵抗が特性に沿い、電流零点でギャップが消える（後でまた放電できる。向きはどちらでも）。ダイオードと同じく解から決まる 2 つの状態で、`"switching": "interpolated"` では放電と消弧の時刻を刻みの中に置き、格子では次の格子点で変わる。どちらも `events.csv` に出す（放電は `close`、消弧は `open`）。消弧と同じ時刻に逆向きに放電し直すと `open` と `close` の両方を出す（ダイオードの状態に導通の向きを含めた）。電流零点は電圧の零点で取る（特性は原点を通って減らないので同じ点。原点の近くの避雷器はほとんど電流を流さず、電流の閾値では 50 Hz で 20 µs 遅れた）。放電の直後は、ギャップのそばの容量が刻みよりずっと速いモードで抵抗に放電する。2S-DIRK はその刻みの終わりで電圧を零の向こうへ行き過ぎさせ、台形則は零のまわりで振動させて、ないはずの電流零点で消弧していた（容量 1 nF、刻み 2 µs で 16 ms までに 151 件）。そこで放電のあとは両方法とも 1 刻みのあいだ後退オイラーの半刻みで進める（放電した刻みの残りと次の刻み）。ギャップの電圧がその刻みで半分より多く下がったときは、もう 1 刻みずつ延ばす（原点のまわりのコンダクタンスが大きい特性では放電のあとの電圧が放電開始の電圧よりずっと低く、1 刻みでは放電の残りがそれを上回った: 40 nF と 0.1 S、刻み 2 µs、放電後 1 V で、台形則は刻みの中の放電の 20 位置すべて、2S-DIRK は 5 位置、格子では両方法とも全部で、放電の 2〜3 刻み後に消弧していた）。定常の初期化と周波数スキャンはギャップを開放とし、定常の電圧が放電開始の電圧に達すると新しい警告 `W262`。放電の遅れ、電圧–時間特性、最小のアーク電流は表さない（零を横切らずに 0 へ減る電圧ではギャップは通電し続ける）。試験: 2 A を 1 µF に入れるランプが C·V_s/I で放電（刻み 3.7 µs の中、2S-DIRK で 1.5e-18 s、台形則で 3.7e-12 s。台形則の差は t = 0+ の解の ε）、放電後の行が特性の上にあり、ギャップなしの抵抗と放電の時刻に閉じるスイッチの組と放電の前は丸めの内、後は後退オイラーの 1 刻みの差が最大 0.45 V（V_s の 5e-4）で放電とともに減り終わりで 3.4e-13 V、放電しないギャップは避雷器のない回路とビット一致（両方法、格子と刻みの中）、50 Hz の正弦の電圧が半周期ごとに放電して電圧の零点で消え（刻み 30 µs で放電 1.3e-8 s・2.5e-8 s、消弧 7.5e-12 s・3.3e-11 s）、行が閉じた式と 2.3e-13 V、50 mH の奥の 1500 V・50 Hz で 1 nF を並べたギャップ（V_s 1000 V）が両方法・刻み 2・20 µs で 60 ms に 11 件（放電、続流の零点ごとに消弧と約 10 µs 後の逆向きの再放電。直す前は 2S-DIRK・2 µs で 685 件）、消弧の電流 2e-3 A 未満、行が刻み 1/20 のスイッチの参照と放電の 3 刻み後から 2.6e-2 V 以内、0.1 S の特性に並べた 1 nF〜1 µF（C/g は刻みの 0.005〜5 倍）で放電後の電圧が放電開始の電圧の 1e-6〜5e-2 の 1204 通り（両方法、格子と刻みの中）で消弧なし、容量なしでは電流の 5 回の反転ごとに同じ時刻の `open` と `close` で行がギャップなしと 3.0e-2 V 以内、例を線路で分けても同じ事象と 1e-9 以内の行（[crates/openkeito-core/tests/gapped_arrester.rs](crates/openkeito-core/tests/gapped_arrester.rs)）
* **py:** `openkeito.ladder` を足した（#109）: 周波数特性のインピーダンスを R・L の梯子にする。`fit_rl_ladder` は Z の表から Z(s) = R0 + sL + Σ R_i s/(s + R_i/L_i)（直流抵抗、直列のインダクタンス、抵抗とインダクタの並列の段を直列に。Foster が L・C の回路で示した第 1 形を、Guillemin の整理のとおり R・L の回路に当てはめたもの）を、(Z − R0)/s を重み |s|/|Z| の vector fitting で当てはめて作り、誤差（|Z| に対する相対）が許容（既定 1e-3）以内で素子がすべて正の最小の段の数を選ぶ。届かないときや正でないときは警告し、`passive` で知らせ、`components` は正でない梯子を断る。`skin_effect_ladder` は丸い導体（中実・中空）の内部インピーダンス（Schelkunoff の式）を 1 Hz〜1 MHz で当てはめる。`RlLadder.components` が `resistor`・`inductor` の部品を出す。試験: 3 種の導体で 6〜8 段、すべて正、表の点で 4.8e-4〜6.8e-4、点の間（40 点/10 倍）で 5.21e-4〜7.08e-4、直流抵抗は厳密、低周波の内部インダクタンスは 2e-3 以内、中実の導体の最も遅い段が I0/I1 の部分分数（J1 の零点）の第 1 段と 2 % 以内。1 km の導体に 1 V を加えた電流が、厳密な Z(s) の数値ラプラス逆変換（Wilcox 1978）と最終値の 1.8e-3 以内（#109 の条件は 1 %。当てはめの寄与は 1.9e-5、10 µs から先は自分の梯子の逆変換と 3.9e-6、刻みの 2 乗で縮む）（[python/tests/test_ladder.py](python/tests/test_ladder.py)）
* **examples:** `gapped_arrester.json`: 50 Hz の系統につながる 2 km の線路の端の直列ギャップ付き避雷器（放電開始 25 kV）。インパルス発生器のサージで 3.00706 ms に放電し、系統の続流（25.9 A）を流して 10.0004 ms の電流零点で消える。`skin_effect_ladder.json`: 1 km の導体と 1 mH・0.1 µF の LC の振動で、表皮効果の RL の梯子（8 段）を通すと 399 1/s で減衰し、直流抵抗と低周波の内部インダクタンスでは 57 1/s（梯子の方が 7 倍速い。振動の周波数での R/(2L) と一致）
* **web:** 図記号 `frequency_dependent_line`（両端に棒のある長方形と `τ(ω)`）。例の一覧に足した（31 例）。段 6 の例 2 つも一覧に足した（33 例）

### Documentation

* `docs/model.md` に周波数依存の線路の節（欄・診断・列・summary）、形式 `0.15`、診断の表に `E233`・`W232`〜`W234`。`docs/numerical-method.md` に周波数依存の線路の節（モード、Yc の段の式、P の再帰的な畳み込み、遅れ、開閉、素子の分け方、フェーザ、精度の数字、急峻な波頭の限界: 遅れの補間の誤差 ½θ(1−θ)h²|g″| と刻みで波頭を解く要）と文献（J. Marti 1982、Gustavsen・Semlyen 1998・1999、Semlyen・Dabuleanu 1975、Morched・Gustavsen・Tartibi 1999）。`docs/python.md` に当てはめの節（Wilcox 1978、Wedepohl・Wilcox 1973）。`docs/capabilities.md` の「まだできないこと」を位相領域の線路とケーブルに直した
* 段 6: `docs/model.md` の非線形素子の節に `sparkover_voltage_v`、形式 `0.15` の追加、診断の表の W262。`docs/numerical-method.md` に直列ギャップ付き避雷器の節（状態・零交差の関数・電圧の零点で消弧する理由・格子と刻みの中・向きの変わる再放電・放電のあとの後退オイラー・最小のアーク電流がないこと）と検証の数字、文献 IEC 60099-1:1991+AMD1:1999（廃止された規格）。`docs/python.md` に RL の梯子の節（形・当てはめ・試験の数字、Foster 1924、Guillemin 1957）。`docs/capabilities.md` に 2 行と例 2 つ、「まだできないこと」に電圧–時間特性のあるギャップと最小のアーク電流で消えるギャップ

## 0.20.0 (2026-12-02)

M12 の段 3（#83 を広げた状態を持つ制御ブロック、#106 の制御で値が変わる抵抗、#107 のサイリスタのターンオフ時間）と段 4（#104 の N 導体の線路と結合 RL、#105 の導体の配置からの線路定数）。モデル形式 `0.14` を足した（段 4 の `nodes` も同じ `0.14` に入れた）。`0.1`〜`0.13` の既存モデルはそのまま読め、新しい欄の既定は今までの動きのまま。v0.19.0 の例（`examples/` の 29 件と `grid_test/` の機器モデル 2 件）の `validate` の出力 31 と `run` の CSV 73 ファイルは v0.19.0 とバイト単位で同じ（summary の status・warnings・events も同じ）。

### Features

* **model, core:** 形式 `0.14` に離散の状態を持つ制御ブロック 6 種を足した（#83）: `timer`（`"on_delay"` は入力が `delay_s` 続けて真で 1、偽で直ちに 0。`"off_delay"` は真のあいだと偽になってから `delay_s` のあいだ 1。IEC 61131-3 の TON・TOF）、`flip_flop`（`set`・`reset`、両方真のときは `dominant`（既定 `"reset"`）、`reset` を書かなければラッチ、`initial_output` 0 か 1。RS・SR）、`hysteresis`（`upper` を超えて 1、`lower` を下回って 0、間は前の値）、`sample_hold`（`hold` が偽のあいだ入力、真になった格子点の入力を保持）、`sampler`（`offset_s` + n `period_s` の入力を、格子点の間は直線で取って次の標本まで保持）、`derivative`（後退差分）。論理の入力は 0.5 以上で真。`interpolated` では `timer`・`flip_flop`・`hysteresis`・`sample_hold` が刻みの中の値を `preview` で返し、時限が刻みの中で切れるとその時刻にゲートが切り替わる（遅れ 0.25 ms、刻み 0.1 ms で 1.25 ms。`grid` では 1.3 ms）。時限の切れる時刻は搬送波の頂点と同じく刻みの中で確かめるので、入力が刻みの終わりで落ちても切れた時刻から刻みの終わりまでゲートが入る。刻みの中でスイッチを切り替えた時刻の入力は `flip_flop`・`hysteresis` の状態に取り込み、刻みの中で始まって終わる set のパルスで入ったスイッチは入ったまま（格子点でもラッチは 1）。`sampler` の標本の番号は浮動小数で数え、刻みよりはるかに短い周期でも桁あふれしない。試験: 真理値表と初期値（4 通り＋ラッチ）、遅れ 2.5 ms の時刻が刻み 100 µs と 10 µs で同じ 6.5 ms、off-delay と遅れ 0、ヒステリシスの切り替わりが三角波の閉じた式（3.75・8.75 ms のあとの格子点）、保持の値、刻みの間の標本（0.37 ms ごと、最初 0.25 ms）がランプの値と 1e-11、微分がランプで傾きと 1e-9、正弦で半刻み前の微分に対して刻みを半分で誤差 1/4、#83 の事例の積分器による代用（時限・ラッチ・ヒステリシス）と刻み 100 µs・10 µs で 1 刻み以内で同じ（[crates/openkeito-core/tests/logic_blocks.rs](crates/openkeito-core/tests/logic_blocks.rs)）
* **model, core:** 形式 `0.14` に部品 `controlled_resistor` を足した（#106）: 抵抗の値（Ω）を制御の信号で与え、`minimum_resistance_ohm`（> 0）と `maximum_resistance_ohm`（任意）で切る。格子点の値を次の刻みのあいだ保つ（`controlled_switch` のゲートと同じ約束）。値が変わったときはスイッチの動作として扱い、出来事は記録しない（行列を作り直し、ダイオードの状態を決め直し、刻みは動作のあとの段: 2S-DIRK では普通の段、台形則では後退オイラーの半刻み 2 つ）。フェーザ解（定常の初期化・周波数スキャン）と t = 0 の制御の前は `initial_resistance_ohm`（既定は下限）。信号が上下限を外れた格子点の数を警告 `W272` で出す。試験: 1 µF・100 V を 1 kΩ から 1 ms で 250 Ω に切り替えた放電が 2 つの指数関数に 2S-DIRK・台形則とも刻みの 2 乗で近づく（10 µs で 9.4e-4 V・1.4e-2 V）、2 値の信号で同じ抵抗の `controlled_switch` と 2S-DIRK・台形則 × `grid`・`interpolated` でビット一致、R(t) = R0(1 + t/τ) の RL が閉じた式に刻みの 1 乗で近づく（4・2・1 µs で I0 の 5.5e-4・2.8e-4・1.4e-4）、上下限と W272、初期値でのフェーザ解、分割した回路と分割しない回路の一致、検証（E130・E132・E102）（[crates/openkeito-core/tests/controlled_resistor.rs](crates/openkeito-core/tests/controlled_resistor.rs)）
* **model, core:** 形式 `0.14` に `thyristor` の `turn_off_time_s`（t_q、既定 0）を足した（#107）: 電流が零になって切れたあと t_q のあいだに順電圧がかかると、ゲートによらず再び導通する（転流の失敗。Mohan・Undeland・Robbins 2003、Rashid 2014 のターンオフ時間）。t_q は、刻みの終わりで導通していたサイリスタが切れた時刻（格子点か刻みの中の時刻）から数え、ダイオードの論理の試しで入って切れただけのものは数えない。試験: 切れてから順電圧まで 3 ms（格子点）・3.03 ms（刻みの中）の回路で、t_q が 1 ns 長ければその時刻に再び導通し、1 ns 短ければ阻止する（2S-DIRK・台形則 × `grid`・`interpolated`）、50 Hz の抵抗負荷で t_q 10.5 ms なら 20 ms の順電圧で再び導通して次の半波の電流が閉じた式と 0.1 % 以内、9.5 ms なら阻止、欄なし・0・形式 `0.13` でビット一致（[crates/openkeito-core/tests/thyristor_turn_off.rs](crates/openkeito-core/tests/thyristor_turn_off.rs)）
* **model, core:** 形式 `0.14` で `pi_line`・`bergeron_line`・`coupled_rl` を N 導体（1〜12）で書けるようにした（#104）: `buses` の代わりに `nodes`（`[[始端の節点], [終端の節点]]`、導体ごとに 1 つ）を書き、行列は同じ欄の名前で N×N（線路の `per_km` の `matrix`、`coupled_rl` の `impedance` と `impedance_changes`）。列は導体を 1 から数えて `I(LINE1.0.1)`…、`I(Z.1)`…、`U(LINE1.1)`…。`bergeron_line` は L·C のモードを N 導体に広げ（Cholesky 分解と Jacobi 回転、添字の順に回すので三相を `nodes` で書いても `buses` とビット一致）、伝搬時間が刻みより短いモードの E230、抵抗のモード間の結合の E231・W231 も N 導体で。結合した RL・容量の素子は 3・6・12 の固定長の配列で、三相は今までどおり 3。新しい診断 `E126`（`buses` と `nodes` の両方・どちらも無い・両端の長さが違う・13 以上。両端とも `gnd` の導体は E123 で、hint が塔脚抵抗でつなぐか `phase=0` で消去するよう言う）と `E232`（N×N でない行列、N ≠ 3 の正相・零相の値）。試験: 三相を `nodes` で書いた `bergeron_line`・`pi_line`・`coupled_rl`（インピーダンスの変更つき）が `buses` と行・定常解・出来事までビット一致（2 方式 × 定常の初期化の有無）、無損失の 1・4・6 導体の線路（離散コサイン変換のモード、Zc 300〜650 Ω、伝搬時間 3〜13 刻み）が開放・整合・短絡の端で各モードの格子図と丸め誤差（最大 8.7e-15）、4 導体の `pi_line` の区間数を倍にすると開放端の電圧の差が 1/4.00（モードが直交の線路と、三相と架空地線でモードへの変換が直交でない線路の両方）、5 導体の `coupled_rl` の定常解が (R + jωL)⁻¹V と 1e-12（[crates/openkeito-core/tests/n_conductors.rs](crates/openkeito-core/tests/n_conductors.rs)）
* **py:** `openkeito.line_constants` を足した（#105）: 導体の位置・半径・直流抵抗・比透磁率、束導体、架空地線（`phase=0` で消去）と大地の抵抗率から、周波数ごとの直列インピーダンスと静電容量の N×N 行列（per km）を計算し、`per_km()` で `pi_line`・`bergeron_line` の `per_km` の形にする。大地帰路は Carson の積分（数値積分、既定）・Carson の級数（k ≤ 5 まで。Dommel が級数を使う範囲で、超えると `ValueError`。`series_terms=0` で配電で使う修正 Carson 式）・複素深さ（Deri ほか 1981）・完全導体から選べ、内部インピーダンスは丸い導体（中実・管）の Schelkunoff の式（修正 Bessel 関数をパッケージ内で計算。|arg z| ≤ π/4 の外は断る）か GMR。`per_km(resistance="modal")` はモードで対角な抵抗だけを残す（非転位で大地帰路のある線路の抵抗は `bergeron_line` の E231 にかかるため）。`frequency_table` は周波数ごとの表。試験: Carson の級数と積分が k = 0.001〜4 で 2e-15、複素深さが Carson と最大 2.8 %、完全導体の大地の上の 1 導体の L・C が閉じた式と丸め誤差、内部インピーダンスが低周波で R_dc(1 + (r/δ)⁴/48) + jωμ0/8π、高周波で表皮効果の漸近、IEEE 4 ノード試験系統（IEEE PES 配電系統解析小委員会の資料、大地の抵抗率 100 Ω·m）の線路の相インピーダンス行列が資料の値と印刷の桁まで（各成分 5.4e-5 Ω/mile 以内）、Kron の縮約・束導体・等価半径（[python/tests/test_line_constants.py](python/tests/test_line_constants.py)）
* **examples:** `ground_wire_line.json`: 三相と架空地線の 4 導体の線路（50 km、`openkeito.line_constants` で作った行列）を開放端へ投入する
* **web:** 新しい 7 種の図記号（抵抗に操作部の破線、`timer`・`S R`・ヒステリシスのループ・`S/H`・`ZOH`・`d/dt`）

### Documentation

* `docs/model.md` に制御で変わる抵抗の節、離散の状態を持つブロックの表の行、サイリスタのターンオフ時間、形式 `0.14`、W272。`docs/numerical-method.md` に離散の状態を持つブロックの節、ターンオフ時間と制御で変わる抵抗の扱い（台形則で半刻みが要る理由と数字）、文献（Rashid 2014、IEC 61131-3:2013、Franklin・Powell・Workman 1998）。`docs/capabilities.md` のできることに 3 行足し、「まだできないこと」から保護と FRT の論理のブロックを外した
* `docs/model.md` に N 導体の線路と結合 RL の節（`nodes`、列の名前、E126・E232）、`docs/numerical-method.md` に N 導体のモード分解（文献 Wedepohl 1963）と試験の数字、`docs/python.md` に線路定数の節（式・試験の数字・文献: Carson 1926、Deri ほか 1981、Schelkunoff 1934、Wedepohl 1963、Galloway ほか 1964、Dommel の EMTP Theory Book、Kersting（修正 Carson 式）、IEEE 4 ノード試験系統の資料、Abramowitz・Stegun）、`docs/capabilities.md` にできること 2 行と例。README の例の数を 30 に

## 0.19.0 (2026-11-30)

M12 の段 1（#72・#73 の t = 0+ の直し、#66 のスイッチの閉・開抵抗、#75 の周波数の外乱の指標、#95 の脱調の判定）と段 2（#96 の LC フィルタと電圧・電流の二重のループ、#97 の仮想インピーダンスでの電流制限、#98 の PLL に対する制動）、#102（しきい値を超える運転点からの定常の開始）。モデル形式 `0.13` を足した。`0.1`〜`0.12` の既存モデルはそのまま読め、新しい欄の既定は今までの動きのまま。v0.18.0 の 28 例の `validate` の出力と `result.csv`・`events.csv`・`phasors.csv`（66 ファイル）は v0.18.0 とバイト単位で同じ。

### Features

* **model, core:** モデル形式 `0.13` を追加: `switch` に `on_resistance_ohm`（有限・`>= 0`・逆数が有限、既定 0 Ω）と `off_resistance_ohm`（有限・`> on_resistance_ohm`・逆数が有限、省略時は理想開放）を足した（#66）。どちらも単独指定可、形式 `0.12` 以下での指定は `E102`、範囲外（非正規化数に近い正の値を含む）は `E130`、`off <= on` は `E132`。トポロジ検査（`Switch::branches`）では閉かつ `on > 0` や開かつ `off` 指定を `Branch::Conductance` として扱い、不要な E142/E143 を出さない。`on == 0` かつ `off` 省略時は従来と完全に同一の理想スイッチ、`on > 0` は純コンダクタンス（補助未知数なし）、`on == 0` かつ `off` 有限は開時に `i_aux = 0` とコンダクタンス `1/off` をスタンプする。`open_at_current_zero`（2S-DIRK・台形則）・`interpolated`・定常初期化（大きさ・位相）・周波数スキャン・制御計測・分割回路に対応し、既定が理想 0/∞ のため W271 は対象外。理想スイッチ＋直列・並列抵抗の等価回路と丸め誤差まで一致し、既存の 28 例（68 CSV・28 validate 出力）は v0.18.0 とバイト単位で同じ（[crates/openkeito-model/tests/switch_resistance.rs](crates/openkeito-model/tests/switch_resistance.rs)、[crates/openkeito-core/tests/switch_resistance.rs](crates/openkeito-core/tests/switch_resistance.rs)）
* **model, core:** モデル形式 `0.13` に `grid_forming_converter` の LC フィルタ `filter` を足した（#96）: `{"type": "lc", "capacitor_susceptance_pu", "damping_resistance_pu", "grid_side_resistance_pu", "grid_side_reactance_pu", "voltage_control_proportional_gain_pu", "voltage_control_integral_gain_per_s", "current_feedforward_gain"}`（既定 0.05・0.5・0.005・0.15・3・200 1/s・0.75）。連系リアクトルが LC フィルタの変換器側になり、フィルタ節点から星形点へ制動抵抗の背後のコンデンサ、母線へ系統側リアクトル（零相 1000 倍）。コンデンサの電圧 v_c を v* = E∠0 − z_v i へ PI で制御し（i_ref = k_p (v* − v_c) + k_i ∫ + F i + j b_c v_c、電流の飽和は i_ref に掛ける）、電流制御は v_c をフィードフォワードして変換器側の電流を追う（Pogaku ほか 2007、D'Arco・Suul・Fosso 2015 の二重のループ）。周波数の制御は、E が系統側リアクトル（θ の周波数で）と仮想インピーダンスの背後から流す仮想の電流を制御の中で台形則で解いたものの電力と電流の比を使う（定常では計測の電力に等しい）。飽和のあいだ電圧の PI の積分は止める。列 `I(<name>.source.a)`（変換器側の電流）・`U(<name>.filter.a)`（コンデンサの電圧）と信号 `vc_d`・`vc_q`・`il_d`・`il_q`・`il_magnitude`（変換器側の電流の大きさ。飽和が制限するのはこちらで、`i_magnitude` は系統側）・`v_d_ref`・`v_q_ref`・`v_control_d`・`v_control_q`・`i_d_virtual`・`i_q_virtual`。定常の初期化では電源が母線とコンデンサの電流を注入し、E e^{jθ} = v_c + z_v i から始まる。SCR 20・3・1.2 でドループ・仮想同期機とも P・Q が 1 s のあいだ運転点の 3.6e-5 pu 以内（25 µs で 9.0e-6、W220 なし）、孤立系の電圧の指令のステップ（k_p 0.1・k_i 300）の 2 組の根が線形化した状態行列（1 刻みの遅れ込み）の根と減衰 0.14 %・周波数 0.014 % 以内、SCR 10 の端子の三相短絡（150 ms）で変換器側の電流は上限 1.1 に対して最大 1.1151（系統側はコンデンサの放電を含め 1.3352）で除去後に戻る。既定の定数は線形化で選び（系統側 0.05 pu ではどの利得でも強い系統で不安定）、時間領域で確かめた: 電圧の制御の利得 105 組（k_p 0.5〜6・k_i 50〜800 1/s・F 0.5〜1）を SCR 50〜1.2・孤立系 × ドループ・仮想同期機 2 種の 18 ケース（50 µs、指令のステップ）で回すと、52 組が全ケースで安定、35 組が全ケースで 1.2 1/s より速く減衰し、既定とその隣の組はその中。不安定は主に F = 1 の強い系統（35 組中 34 組、SCR 50）で、孤立系ではどの組も安定（既定では回さない試験 `a_sweep_of_the_gains_of_the_voltage_control`）。既定は SCR 50 と孤立系で 50・20 µs とも減衰する（`the_defaults_of_the_filter_are_stable_behind_a_strong_grid_and_in_an_island`）。制動抵抗 0 では電流の制限中にコンデンサと系統側リアクトルの共振（約 580 Hz）が鳴り続ける。故障応答の刻みの収束は 1 次（100・50・25 µs で 12.5 µs との差 0.096・0.048・0.024）（[crates/openkeito-core/tests/grid_forming_lc.rs](crates/openkeito-core/tests/grid_forming_lc.rs)）
* **model, core:** 形式 `0.13` に `grid_forming_converter` の電流制限の方式 `current_limit_method` を足した（#97）: `{"type": "saturation"}`（既定、今までの電流の飽和）または `{"type": "virtual_impedance", "threshold_pu", "resistance_gain_pu", "x_over_r", "filter_time_constant_s"}`（LC フィルタが要る。既定 1・端子の故障が E = 1 で `current_limit_pu` に収まる利得・5・20 ms）。系統側の電流の大きさ（一次遅れの後）がしきい値を超えた分に比例する仮想インピーダンス R = k max(0, |i|_f − I_th)、X = σR をコンデンサの電圧の指令から引く（Paquette・Divan 2015 の仮想インピーダンスでの電流制限を、Qoria ほか 2020b の式 (3a)(3b) のしきい値つきの形で）。後ろに電流の飽和が残る。信号 `vi_resistance`・`vi_reactance`・`limit_active`（どちらかの制限が効いているとき 1、W296 はこれを読む）。端子の故障 0.5 s の準定常の電流が E = |z_g + r_f + R(I)(1 + jσ)| I の解と 0.1 % 以内（SCR 10・1.2）、しきい値に届かない故障で電流の飽和の実行とビットで同じ。SCR 1.2 の端子の故障 1 s のあと、仮想同期機（H = 2 s・D = 20）は電流の飽和では戻らず（W296）、仮想インピーダンスでは戻る。既定の 2 倍の利得（遅れ 5 ms）では仮想インピーダンスの輪が振動する
* **model, core:** 形式 `0.13` に仮想同期機の制動の基準 `damping_reference` を足した（#98）: `"reference"`（既定、今までどおり）または `"pll"`（母線の電圧の PLL の周波数に対して制動し、ドループ k を別に置く: 2H dω/dt = p_ref − p − D(ω − ω_pll) − k(ω − ω_ref)。欄 `droop_gain_pu`（既定 D）・`pll_natural_frequency_hz`（既定 20）・`pll_damping`（既定 0.707）、D'Arco・Suul・Fosso 2015 の形）。系統の周波数の −0.2 Hz のステップのあとの準定常の電力が、`"reference"` で −DΔf/f0、`"pll"` で −kΔf/f0 と 0.03 % 以内（D = 20 と 40 で同じ、k = 0 で戻る。LC フィルタ付きでも同じ）。PLL 5・10・20 Hz で電力の指令のステップのあとの動揺の根が線形化の式と 0.05 % 以内（σ 1.40・1.62・1.69 1/s。基準に対する制動の D/(4H) = 2.5 より小さい）
* **model, core:** 診断 `W297`: 仮想インピーダンスで電流を制限する `grid_forming_converter` の運転点の電流（|S|/V）がしきい値を超える。そのときも定常から始まるようにした（#102）: 初期化の E に運転点の電流での制限の仮想インピーダンス z_l を入れ（E e^{jθ} = v_c + (z_v + z_l) i）、周波数の制御の仮想の回路は z_l を t = 0 の値までで入れる（信号 `vi_resistance_virtual` = min(R, R(0))・`vi_reactance_virtual`）。しきい値の下から始まる実行は R(0) = 0 でビット一致（例 29 件と、LC フィルタ・仮想インピーダンス・仮想同期機の装置での要件ファイルの 54 ケースの CSV がバイト一致）、故障中は周波数の制御が制限前の電流を見る。SCR 10・1.05 pu・`resistance_gain_pu` 0.1 でドループ・仮想同期機とも 5 s のあいだ P 1.4e-5・Q 2.8e-5 pu 以内（W220 なし、W296 は効き続けるので出る）。ただし急な仮想インピーダンスではこの定常が不安定で、既定の利得（1.49、傾き d(|z_l| I)/dI = k|1+jσ|(2I−I_th) = 8.4 pu）では遅れ 20 ms で約 100 Hz の振動になり 0.2 s で離れ（|i| の遅れと、仮想インピーダンスのリアクタンス分の傾きが系統側のインダクタンスを通して作る輪。電圧の制御を硬くしても消えず、σ ≤ 1 で減衰する）、50 ms では周波数の制御（角）が関わる遅い不安定で Q が 8 s で 6e-3〜9e-3 pu ずれていく（電圧のドループを 0 にしても残る）。`W297` の文にそう書き、hint はまずしきい値（と `current_limit_pu`）を運転点の電流より上げることを勧め、利得を小さくする案にはそのとき故障の電流をほとんど飽和が抑えることを添えた。既定は変えていない（故障を上限に収める傾きと、しきい値の上の平衡の安定は、どの既定でも両立しない）。z_l をすべて仮想の回路に入れる形（SCR 1.2 の端子の故障 0.5・1 s のあと仮想同期機が 7・8 回転）、ρ を z_l なし・p_v を z_l ありの 2 回路の形（同じく 2 回転）、z_l に 1 s の遅れの形は故障の振る舞いを悪くしたので採らなかった。上から始めて指令を上げると、仮想の回路が R(0) のままなので指令より少なく出す（1.05 から 1.08 pu で 1.055）。下げる向きは追う。`W295` の hint に、LC フィルタでは飽和が変換器側の電流（コンデンサの電流を含む）に掛かることを足した
* **model:** 診断 `E291`: `grid_forming_converter` の欄が別の欄を要る（LC フィルタの無い仮想インピーダンスの制限、基準の周波数に対する制動での PLL の定数と `droop_gain_pu`）。`filter`・`current_limit_method`・`damping_reference` 等を形式 `0.12` 以下で書くと E102
* **cli, web:** `topology` と回路の照合で、端子でない内部の節点の電圧（`U(<name>.filter.a)`）を端子と比べない。図の上では内部の節点の量（`I(G1.source.a)`、`U(G1.filter.a)`）を列の一覧にだけ出す
* **examples:** `grid_forming_lc.json`（`grid_forming.json` の変換器に LC フィルタ、PLL に対する制動、仮想インピーダンスでの制限。`web/examples.json` にも足した）
* **py:** 周波数の外乱の指標を `openkeito.metrics` に足した（#75）: `nadir`（外乱のあとの最小、`direction="up"` で最大。3 行の放物線で補う）、`rocof`（窓 w の (f(t + w) − f(t))/w の絶対値の最大と窓の始まり。窓は行の整数倍、窓の始まりの範囲を指定できる）、`quasi_steady`（区間の平均）、まとめた `frequency_response`（`FrequencyResponse`: 向き（既定 `"auto"` は初期値からの振れの大きい側）・初期値・Nadir とその時刻・RoCoF とその窓・準定常の値・帯 `band` に入る整定時間。時刻は外乱から）。グリッドコードの値は持たず、窓と帯は利用者が与える。f0 − a(1 − e^{−t/τ}) の RoCoF（窓 100・500 ms）が閉じた式と 1e-9、ζ = 0.3 の 2 次系の Nadir が 1e-10（1 ms の行）、`examples/machine_avr_governor.json` の負荷ステップ（0.1 pu、H = 3.5 s）の最初の 100 ms の RoCoF が ΔP·f0/(2H) = 0.857 Hz/s に対して 0.842（1.8 % 小さい）。要件ファイルの指標 `rocof`（`window_s`、`from`・`delay_s`・`within_s`。`window_s` が行の整数倍でなければ E514）も足した
* **py:** grid-forming 変換器の脱調（極すべり）を結果から数える `openkeito.metrics.pole_slips`（#95）: 角（`<name>.theta`）と利用者が選ぶ基準の角（遠い母線の `pll` の角、または `frequency_hz` で系統の電源の角）の差を巻き戻し、π の奇数倍を横切った回数・時刻（行の間を直線で補う）・向き・正味・回転数を返す（`PoleSlips`）。行ごとの差の変化が `max_step_rad`（既定 1/4 回転）を超えると理由付きで `ValueError`。要件ファイルの指標 `pole_slips`（`signal` だけ。`reference`: 既定 `"grid"` は系統の等価回路の内部電圧の角で、波形の外乱の角の変化は 1 刻み前の `grid_angle` から `reference_change_rad` として渡すので 100° の位相の跳びも判定できる。または信号の名前。`"max": 0` で「すべり 0」）。core の警告と部品の欄は作らず、モデル形式は変えない（W296 とは別のことを言う）。合成の角（±1・±3 回すべる、π − 1e-3 まで揺れて戻る）で回数と時刻が 1e-12 s 以内、1.4π まで振れて戻る角は 2 回（正味 0、時刻 1e-6 s）、SCR 1.2 の長い故障 17 件（戻らない 7 件は 0・1・9・10・0・1・1 回、戻る 2 件は 0・1 回、長い故障の試験の 8 件は 2 s の故障だけ 1 回）で同じ列から別の方法（複素数の偏角の跳び）で数えた回数と一致。`grid_forming_requirements.json` に「すべり 0」を足しても 18 件の判定は変わらない（[python/tests/test_pole_slips.py](python/tests/test_pole_slips.py)）

### Bug Fixes

* **core:** `t = 0+` の解（既定 `ε = 1e-6·h` の後退オイラー）で、大きなコンデンサの両側が高抵抗だけで大地につながる回路が `α·C` の膨張により誤って特異（E200）と判定される不具合を直した（#72）。既定 `ε = 1e-6·h` が特異になったときのみ通常刻み `α_regular` の可解性を確かめ（ここでも特異ならそのまま E200）、可解なら `ε` を 10 倍ずつ上限 `1/α_regular` まで広げて条件数見積もりが `max(1e11, 10·cond_reg)` 以下になる最小の `ε` で解く（最後の候補 `1/α_regular` は条件数上限なしで採用）。`ε` を広げたときは警告 `W222` を出し、定常初期化の 0 行目は広げた `ε` で比較する。`BergeronLine` も `t = 0+` で `1/stage.alpha` を使う。既存の 28 例（68 CSV・28 validate 出力）は v0.18.0 とバイト単位で不変（回帰テスト: [crates/openkeito-core/tests/t0_initial.rs](crates/openkeito-core/tests/t0_initial.rs)）
* **core:** `t = 0+` の解の電圧・電流のとがり（`L·ΔI/ε`、`C·ΔV/ε`）がダイオード・サイリスタの切り替えしきい値（`self.peaks`）、W271 の最大値（`DefaultStress`）、およびスイッチ・故障の電流零点遮断の最大電流（`Breaker::i_peak`）に混入する不具合を直した（#73）。`stage.is_initial()` の解はこれらに数えない。既存の 28 例（68 CSV・28 validate 出力）は v0.18.0 とバイト単位で不変（回帰テスト: [crates/openkeito-core/tests/t0_initial.rs](crates/openkeito-core/tests/t0_initial.rs)）

### Documentation

* `docs/model.md` に LC フィルタと電圧の制御・仮想インピーダンスでの電流制限・PLL に対する制動・スイッチの閉・開抵抗、`docs/numerical-method.md` にその式・初期化・検証の表と文献（D'Arco・Suul・Fosso 2015、Paquette・Divan 2015、Qoria ほか 2020b、Pogaku・Prodanović・Green 2007）、`docs/python.md` に周波数の外乱の指標と `pole_slips`。`docs/capabilities.md` の「まだできないこと」から LC フィルタ・仮想インピーダンス・PLL に対する制動・脱調の判定・周波数の指標・スイッチの抵抗・t = 0+ の 2 件を外し、できることの表と例の一覧に足した

### Build・CI

* debug ビルドのデバッグ情報を行番号だけにし（`[profile.dev]` の `debug = "line-tables-only"`、`incremental = false`）、依存クレートからは外した（`[profile.dev.package."*"]` の `debug = false`）。新しい target で `cargo build`・`cargo test --no-run`・feature `dll` 付きの `cargo test --no-run` が 7.46 GB・118 s から 2.64 GB・76 s になる。リリースビルドと結果は変わらない（#99）

## 0.18.0 (2026-11-29)

issue #57・#58: grid-forming 変換器の平均値モデル `grid_forming_converter` を足した（モデル形式 `0.12`）。`0.1`〜`0.11` の既存モデルはそのまま読め、v0.17.0 の 27 例の `result.csv`・`events.csv`・`phasors.csv`（63 ファイル）は v0.17.0 とバイト単位で同じ。

### Features

* **model, core:** モデル形式 `0.12` を追加: 部品 `grid_forming_converter`（#57）。連系リアクトルの背後の三相の制御電圧源で、系統に対しては内部電圧 E∠θ をリアクトルと仮想インピーダンスの背後に置いた電圧源になる。欄は `grid_following_converter` と同じ名前・意味・既定（定格・リアクトル・`current_limit_pu`・`priority`・`current_time_constant_s`・`dc_voltage_kv`・`modulation_limit`・`dc_nodes`・`operating_point`）に、`active_power_control`（`{"type": "droop", "droop_pu", "filter_time_constant_s"}`、既定 5 %・20 ms、または `{"type": "virtual_synchronous_machine", "inertia_constant_s", "damping_pu"}`）、`reactive_power_droop_pu`（既定 0.05）、`reactive_power_filter_time_constant_s`（既定 20 ms）、`voltage_integral_gain_per_s`（既定 0）、`virtual_resistance_pu`・`virtual_reactance_pu`（既定 0）、`reference`（`active_power_mw`・`reactive_power_mvar`・`voltage_kv`・`frequency_hz`、数か信号、省略は運転点の値）を足したもの。ドループ（電力の計測の一次遅れ付き）と仮想同期機（基準の周波数に対する制動）は同じ一次遅れ K/(1+sT) の周波数の制御になり（D'Arco・Suul 2014）、H = T/(2m)・D = 1/m で同じ実行になる（差 0）。制御はブロックに展開し、信号は `<name>.<...>`（`theta`・`frequency_hz`・`p`・`q`・`emf`・`i_d_cmd`・`limited`・`limit_ratio`・`p_virtual` ほか）。周波数の制御の遅れは 0 から始まる（静止からの起動や W292 でも周波数は基準から始まる）
* **model, core:** 潮流からの開始: 位相の解では運転点の電流源 conj(S/(3V))、t = 0 に解の端子の電圧と電流から内部の角と電圧 E e^{jθ} = v + z i を決める。SCR 20・3・1.2（X/R 10）で、ドループ・仮想同期機とも P・Q が 1 s のあいだ運転点の 3.2e-6 pu 以内（50 µs、2S-DIRK）。定常の初期化でない実行は E = v_ref で静止から始まる
* **model, core:** 電流の制限（#58、電流の飽和）: 電流指令は、内部電圧がリアクトルと仮想インピーダンスの背後から流す電流を制御の中の RL 回路として台形則で解いたもの（動的な仮想インピーダンス）。これを `current_limit_pu` と `priority` で制限し、GFL と同じ電流制御で追う。周波数の制御には、制限の前の電流指令の電力 v_d i_d_cmd + v_q i_q_cmd（virtual power feedback、Kkuni・Yang 2024）を返し、その利得を上限/|i_cmd| で下げる（過電流のあいだ droop の利得を 1/10 にする Qoria ほか 2020 の方法の連続な形。元の論文の電流の制限は仮想インピーダンスで、著者はこの方法では位相の跳びのあとの再同期が遅れると示し、交流電圧の指令の大きさで利得を変える式を勧めている）。制限の中に安定な釣り合いが無く（不安定な交点はある）、故障を乗り切れば除去後に制限から抜けて電圧源に戻る。制限中は電圧の積分を止める。端子の三相短絡（150 ms）で電流は上限 1.1 に対して最大 1.1015、除去の 0.34 s 後に P が運転点の 1 % 以内、内部の角と系統の角の差は 2.4° 以内。SCR 1.2・0.8 pu・無効分の優先の端子の故障 0.1・0.5・1・2 s で、ドループ（5 %・20 ms）も仮想同期機（H = 2 s・D = 20）も制限から抜けて運転点に戻る（2 s の故障では系統より 1 回転多く回ってから戻る）。戻るかは過渡安定の限界で、故障の長さ・慣性と制動・運転点で決まる。同じ系統で H = 1 s・D = 10 の 0.5 s、有効分の優先の 1 s、1.0 pu の 0.5 s の故障では、除去の後 15 s のあいだ制限に出入りし続けて戻らない（脱調するか、動揺が収まらない）。制限に当たらない故障では制限の無い実行とビットで同じ
* **core:** `grid_forming_converter` の電源は、刻みの中を定格周波数の正弦で補間して信号をたどる（直線の弦を 2S-DIRK の段が見ると、電圧源では電流の誤差になる。直線のままなら起動のずれは最大 4.4e-5 pu）。`grid_following_converter` とほかの制御電源は今までどおり直線
* **model:** 診断 `W295`: `grid_forming_converter` の運転点の電流が `current_limit_pu` を超える（制限の中で始まり、運転点を離れる）。E290・W290〜W294 は同じ意味で GFM にも出る
* **core:** 実行の警告 `W296`: `grid_forming_converter` が実行の最後の 0.5 s のどこかで電流の制限に当たった（故障の途中かその直後で終わった、脱調するか動揺が収まらずに制限に出入りし続ける、または参照が制限を超える電流を求める）。戻らない変換器は一度に最大 0.31 s 制限の外に出るので、終わりの 1 点だけでは見落とす
* **py:** `openkeito.gridtest` は `grid_forming_converter` の運転点からも接続点の電圧を取る。例の要件ファイル `examples/grid_test/grid_forming_requirements.json`（機器 `grid_forming_device.json`、SCR 10〜1.2 × 故障・位相の跳び・電圧のステップの 18 ケース、電流の大きさの判定付き）が 18 件とも通る
* **web:** `grid_forming_converter` の図記号（変換器の枠に小さな `V`。記号 65 種）
* **examples:** `grid_forming.json`（SCR 1.2 の弱い系統で仮想同期機の電力指令のステップと三相故障。20・50・100 µs で安定）

### Documentation & Paper

* `docs/model.md` に「Grid-forming converter」、`docs/numerical-method.md` に制御の式・初期化・電流の制限と巻き上がりの防止・検証の表と文献（D'Arco・Suul 2014、Pogaku ほか 2007、Rosso ほか 2021、Qoria ほか 2020 の 2 編、Kkuni・Yang 2024、Rokrok ほか 2022、Arjomandi-Nezhad ほか 2024、Kundur 1994）。仮想同期機の動揺は、変換器の式（揺動・指令の回路・電流制御・系統のインダクタンス・1 刻み遅れの virtual power）を線形化した根と比べる（減衰 2.5129 対 2.5134 1/s）。`docs/capabilities.md` の「まだできないこと」から grid-forming を外し、LC フィルタと電圧の制御のある GFM・仮想インピーダンスでの電流制限・系統の周波数に対する制動を足した
* **paper:** `paper/figures/grid_forming.py`（例 `grid_forming.json` の電力のステップと故障の 3 面の図、要件ファイルの 18 ケースの表）を `paper/make.py` と `python/tests/test_paper_figures.py` に足した
* `crates/openkeito-wasm/tests/compare.mjs`: `events.csv` の遮断電流は、実行の `result.csv` の電流の最大を尺度にして比べる（電流零点で開くと値が 0 に近く、それ自身の尺度が無い）。差の表を測り直した

## 0.17.0 (2026-11-29)

issue #78: `grid_following_converter` に DC 側の端子 `dc_nodes` を足し、変調の上限が実際の DC 電圧に追従するようにした（モデル形式 `0.11`）。`0.1`〜`0.10` の既存モデルはそのまま読め、結果も変わらない。

issue #61: IEEE/CIGRE 標準インターフェース（CIGRE TB 958 の real-code の DLL、V1.1）の制御 DLL を読み込む制御ブロック `dll` を足した（同じ形式 `0.11`、Windows x64、cargo の feature `dll` は既定で off）。既定のビルド・WebAssembly・MCP サーバーは DLL を読まず、ブロックを E321 で断る。v0.16.0 の 27 例の `result.csv`・`events.csv` は feature を切っても入れても v0.16.0 とバイト単位で同じ。

issue #85: `"switching": "interpolated"` の刻みの中の先読みで `pll` の角を周波数どおりに進めるよう直した。形式 `0.10` 以上のモデルで PLL の角からゲートを作るものは結果が変わる（Bug Fixes）。既存の 27 例は変わらない。

### Features

* **model, core:** モデル形式 `0.11` を追加: `grid_following_converter` の `dc_nodes`（[+, −]）。指定すると、変換器は電源の電力 p_dc = e_d·i_d + e_q·i_q を DC 側から電流 i_dc = p_dc·S / max(V_dc, dc_voltage_kv/10) として引き（`dc_nodes[0]` から変換器を通って `dc_nodes[1]` へ。列 `I(<name>.dc)`、交流の電源と同じく 1 刻み遅れ）、電圧の上限を刻みごとの `modulation_limit`·V_dc/2 にする。信号 `<name>.v_dc`（V）・`<name>.e_max`（pu）・`<name>.p_dc`（pu）・`<name>.i_dc`（A）を出す。`dc_voltage_kv` は DC の定格の意味になる。DC 側の電流は定常の初期化でフェーザを持たず、t = 0 の信号から始まる。DC 節点が同じで E123、母線の相の節点で E123、ほかに何も保たない DC 節点は E143、`0.10` 以下での使用は E102。定常で、DC の電力と母線の電力＋リアクトルの R·|i|² の差は台形則で定格の 2.9e-10（50 µs。`2s-dirk` は 1.4e-5: L 安定な方法がリアクトルのエネルギーをわずかに減衰させる分）。DC リンク（C と抵抗）と Vdc の PI では、同じ DC 側をブロックと `controlled_current_source` で組んだものと DC 電圧が 1e-9 以内で同じ。DC 電圧を 12 → 9 kV に下げると上限は 1.286 → 0.964 pu になり、1 pu の有効電流に届かなくなる（一定の上限では届く）（[crates/openkeito-core/tests/converter_dc.rs](crates/openkeito-core/tests/converter_dc.rs)）
* **model, core:** `pi_dq` の `output_max` に信号の名前を書けるようにした（形式 `0.11`。負の値は 0 とみなす）
* **model:** 定常の初期化で部品を除外したときの部分回路の検査（E183）で、変換器の DC 節点を、ほかの含まれる部品が保たない限りフェーザの解から外す（ソルバはその節点を 0 に置く）
* **model:** 警告 `W294`: 定常の初期化で、`dc_nodes` の節点を保つ部品（DC リンクのコンデンサ・抵抗など）が `include` のまま。DC 節点はフェーザの解で 0 V になり、変換器は電圧の上限 0 で始まって DC 側が充電されない。hint は DC 側の部品を `"initialization": "exclude"` にして初期値を与えること（0 でない直流電源なら今までどおり E180）
* **core:** 定常からのずれの検査（W220）で、フェーザの解が決めない量を比べないようにした: 含まれる部品が保たない節点（除外した部品だけ、または変換器の DC 側だけがつながる節点）の電圧と、除外した部品の電流。`dc_nodes` の DC 側を除外して定常から始めると、AC 側が定常のままでも DC の電圧（12 kV）を 0 と比べて必ず W220 が出ていた。除外した部品のある既存のモデルでも、それらの節点・電流のずれは数えなくなる（`phasors.csv` は変わらない）
* **core:** `pi_dq` の信号の上限が有限でないとき（+inf・−inf を含む）、出力を NaN にして止める（E251）。スカラーのブロックの信号の上限と同じ扱い

* **model, core, cli:** 制御ブロック `dll`（形式 `0.11`、#61）: `path`（モデルのファイルのフォルダからの相対。絶対パス・`..`・`.dll` で終わらない名前は E320）、`inputs`（DLL の入力の端子の値ごとに 1 つの信号、端子の順、幅 w の端子は w 個）、`outputs`（出力の値ごとの名前。信号は `<name>.<output>`。無い・重複・英数字と `_` 以外は E322）、`parameters`（名前で指定、ほかは DLL の既定値）。DLL は Win32 の `LoadLibraryExW`・`GetProcAddress` で読み（新しい依存なし）、t = 0 に `Model_FirstCall`（あれば）・`Model_CheckParameters`・`Model_Initialize`、t = 0 と DLL の `FixedStepBaseSampleTime` ごとに `Model_Outputs`（`Time` は格子点の時刻、入力はその格子点の信号）を呼び、その間は出力を保持する（ZOH。Python の `control_period_s` と同じ規則）。終わり（失敗のあとも）に `Model_Terminate`。`Model_Iterate`・`Model_PrintInfo` は呼ばない。入力・出力・パラメータは x64 の C の構造体の並び（各値をその型の大きさの倍数に置く）で渡し、整数の端子には最も近い整数を型の範囲に収めて渡す。呼ぶ順・時機・刻みの決まりは公開資料で確かめられた範囲（TB 958 の概要、IEEE P3597 の計画のページ、EMTHub の公開の例と文書）を超える部分を OpenKeito の規則として `docs/numerical-method.md` に書いた（TB 958 の本文は読んでいない）
* **core:** feature `dll`（`openkeito-core`。`openkeito-cli`・`openkeito-py` にも同名の feature）: Windows x64 だけで DLL を読む。ほかの OS・既定のビルドでは `dll` ブロックごとに E321
* **model, core:** 診断 `E320`〜`E329`・`W320`: パス（E320）、DLL を読まないビルド（E321）、ブロックの出力とパラメータ（E322）、読めない DLL・関数の無い DLL（E323。Windows の誤り 126・193 の意味を添える）、インターフェースの版が 1 でない・RMS 専用（E324）、入出力の数と端子の幅の和の食い違い・数でない端子（E325。端子の名前と幅を並べる）、パラメータ（名前・整数の型・DLL の最小と最大、E326。インターフェースの決めていない型（1〜10 以外）のパラメータは、ブロックが値を与えなくても E326 にし、パラメータの構造体を並べる前に止める）、`FixedStepBaseSampleTime` が `time_step_s` の整数倍でない（E327）、DLL の返した誤り（E328。関数・時刻・`LastErrorMessage`。それまでの行は残る）、ブロックのループの中の `dll`（E329）、DLL のメッセージ（返り値 1）と `Model_Terminate` の失敗（W320）。E323〜E327 は `openkeito validate` と `run` の前に、E328 は実行中に出て `summary.json` に残る
* **cli:** `summary.json` に `control_dlls`（ブロックごとに DLL の `model_name`・`model_version`・`interface_version`・`sample_time_s`・`every_steps`・`calls`・`messages`・`first_message`・`terminate_error`。`dll` ブロックの無いモデルには無い）。`openkeito validate`・`run`・`batch` は `dll` のパスをモデルのファイルのフォルダから（バッチの中に書いたモデルはバッチのファイルのフォルダから）読む
* **py:** `openkeito.run`・`validate`（とコールバック付きの `run`）はパスで渡したモデルの `dll` をそのフォルダから読む（`_native` の引数 `model_dir`）。dict・JSON の文字列のモデルは今のディレクトリから
* **mcp:** MCP サーバーの `validate_model`・`run_model` は `dll` ブロックのあるモデルを E321 で断る（パッケージを feature `dll` で作っても）
* **web:** `dll` の図記号（枠に `DLL`。記号 64 種）と、フォームの信号の候補に `<name>.<output>`

### Bug Fixes

* **core:** `"switching": "interpolated"` の先読みで、`pll` の角を格子点の周波数で進める（θ_k + ω_k (t − t_k)。周波数・d・q は格子点の値のまま）（#85）。これまで角は刻みの間止まり、PLL の角から状態を持たないブロックで作ったゲートは格子点でしか変わらなかった。直る範囲は 2 つ: (1) 点弧のパルス（`expression` の `floor`）。6 パルスの橋で点弧の時刻の誤差が 20 µs の刻みで 6.7e-6 s → 5.6e-17 s。(2) PLL の角から作る PWM（`dq0_to_abc` の相と `triangle_wave` を `comparator` で比べる）。1 kHz の搬送波・50 µs のハーフブリッジで、これまでは格子点で余分な短いパルスが出て事象が 421（`sine_wave` で作った同じ波なら 401）、電流が 0.59 A ずれていた（第三者の確かめでは別のモデルで最大 10 A）。直したあとは事象 401、時刻の差 4.9e-17 s、電流の差 4.8e-12 A（[crates/openkeito-core/tests/thyristor.rs](crates/openkeito-core/tests/thyristor.rs)、[crates/openkeito-core/tests/pll_gates.rs](crates/openkeito-core/tests/pll_gates.rs)）。**形式 `0.10` 以上（または `interpolated` を書いた）モデルで、PLL の角からゲートを作るもの（PWM 変換器の詳細なスイッチングのモデルなど）は結果が変わる。** 形式 `0.9` 以下で `switching` を書かないモデルは `grid` なので変わらない。既存の 27 例は `result.csv`・`events.csv` がバイト単位で同じ。周波数が動く間は、先読みの角と格子点の角（台形則）の差は h²/2 |dω/dt| の程度（55 Hz の入力に引き込む PLL で 4e-9 s 以内、余分なパルスなし）

### Library API

* **model:** `ControlSpec::outputs`・`Control::outputs` が `Vec<&'static str>` から `Vec<&str>` に変わった（`dll` の出力の名前はモデルが決める）。`openkeito_core::Simulator::from_model_in(model, dir)`（`dll` のパスの基準のフォルダ）、`openkeito_core::dll::{check, supported, DllReport}`、`RunStats::dlls`、`SimError::Dll`、`openkeito_cli::validate_report_in`、`RunOptions::model_dir`・`CaseInput::dir` を足した（`RunOptions` を構造体の式で作るコードは直す必要がある）
* **model:** `PiDq::output_max` の型が `Option<f64>` から `Option<LimitValue>` に変わった（数か信号の名前）。JSON の読み書きは今までどおりだが、Rust のライブラリとして `openkeito-model` を使うコードは直す必要がある（0.y の minor の上げ）

### Documentation & Paper

* **docs:** `docs/model.md`（Control DLLs の節、ブロックの表、形式 `0.11`、診断の表 E320–E329・W320、制御ブロックは 33 種）、`docs/numerical-method.md`（Control DLLs: 公開資料で確かめたことと、確かめられず OpenKeito が決めた規則（呼ぶ順、整数倍の刻みと保持、`Time`、並び、返り値、版、同じ格子点を 2 度評価するとき）、検証の数字。文献に CIGRE TB 958・IEEE P3597・EMTHub）、`docs/python.md`（Control DLLs）、`docs/mcp.md`、`SECURITY.md`（DLL は利用者の権限で動くコード、信頼できるものだけを読む）、`docs/capabilities.md`、`README.md`、`AGENTS.md`・`CONTRIBUTING.md`（feature `dll` の検査）、`web/README.md`、`crates/openkeito-test-dll/README.md`
* **docs:** `docs/model.md`（Grid-following converter の Dc side、形式 `0.11`、`pi_dq`、DC の定格電圧の既定、W220 で比べる量、W294、Cost の値は `dc_nodes` なしで測ったこと）、`docs/numerical-method.md`（Averaged converter の Dc side。DC の電流と電源の電力は電流が 1 刻みずれる）、`README.md`、`AGENTS.md`

### Tests

* **core, cli, model:** 検証用の DLL `crates/openkeito-test-dll`（公開しない Rust の `cdylib`、PLL と dq の電流制御を OpenKeito のブロックと同じ演算の順で書いたもの。テストが rustc で刻み・版・`Model_Outputs` の有無・知らない型のパラメータの違う版を作る）で、SCR 3（X/R 10）の 6.6 kV 系統に 0.15 pu のフィルタでつないだ電圧源の閉ループ（50 µs、2 s、d 軸の電流指令 0.5 → 1 pu のステップ、3 Ω の三相故障 1.0〜1.15 s）。同じ制御をブロック（`pll`・`abc_to_dq0`・`sum`・`gain`・`pi_dq`・`dq0_to_abc`）で組んだ結果と相電流の差 0（基準は定格の 1e-9）。DLL の刻みを 4 倍（200 µs）にすると呼び出しは 1 + 40000/4 = 10001 回で、同じ Rust のコードを 4 刻みごとのコントローラーのコールバックで呼んだ結果と差 0（パラメータはどちらもモデルの文字列から読む。数の読み取りが Rust のリテラルと最後の 1 桁違いうるため）。`uint8_T` の端子を `real64_T` の配列の間に置いて並びの詰め物を確かめ、E323（無いファイル・DLL でないファイル（誤り 193）・`Model_Outputs` の無い DLL）、E324（版 2）、E325、E326、E327（50 µs に対して 20 µs）、E328（`Model_Outputs` の 0.3 s、`Model_CheckParameters`、`Model_Initialize`）、W320、コマンドでの `summary.json`・別のフォルダからの実行・バッチ（400 V の閉ループ 0.1 s: 相電流は最大 21.6 A で指令 20 A に 2 % 以内で追従し、同じ制御をブロックで組んだコマンドの実行と差 0）、同じ DLL を PLL の比例ゲインの違う 2 つのブロックで使う実行（回路はブロックの制御が決め、DLL は読むだけ。2 つの角は最大 4.9e-3 rad 違い、出力はそれぞれのブロックだけの実行とビットで一致し、呼び出しはそれぞれ 1 + 2000 回）、6 ケースのバッチの `--jobs 1` と `--jobs 4` で `result.csv`・`events.csv` がバイト単位で同じ、feature なしの E321（コマンド・ブラウザの使うライブラリ）、モデルの E320・E322・E102・E329、`#[repr(C)]` の構造体の x64 での位置。Windows の CI に feature `dll` の clippy と test を足した
* **core, model:** `dc_nodes` の極性（`["dc","gnd"]`・`["gnd","n"]`・`["p","n"]` で V_dc・e_max・i_dc・`I(PV1.dc)` が 1e-12 以内で同じ）、割る数の下限（V_dc 500 V で i_dc = p_dc·S/1200 V）、W294 と、除外した DC 側では W220 が出ないこと（DC 電圧の基準のステップの無いケース）、`pi_dq` の信号の上限（上限が下がると出力がすぐ従い積分を止める、負は 0、有限でなければ止まる、E102・E170・E171・E130）

## 0.16.1 (2026-11-29)

文書と著者の表記だけを直した版。コードは 0.16.0 と同じで、計算の結果は変わらない（既存の 27 例の `result.csv`・`events.csv` は 0.16.0 とバイト単位で同じ）。

### Documentation & Paper

* **docs:** 著者・著作権者の表記を「The OpenKeito contributors」から作者の名前にそろえた（`CITATION.cff`・`.zenodo.json` は姓が先）: `LICENSE-MIT`、`README.md`、`CITATION.cff`（ORCID 付き）、`Cargo.toml` と `pyproject.toml` の `authors`。`.zenodo.json` にデュアルライセンス（MIT OR Apache-2.0）を明記した（#74）
* **docs:** `README.md` を公開版向けに書き直した（何ができるか、特徴、始め方、引用、ライセンス。ほかのツールとの比較は入れない）。部品の一覧・例の表・制約・Roadmap は新しい `docs/capabilities.md` に移した: できることの各行に確かめているテストか例へのリンクを付け、まだできないことを表にした。`AGENTS.md` の未決の参照先も `docs/capabilities.md` に替えた。`docs/numerical-method.md` の WebAssembly の差の段落に、`events.csv` で測った差（1.6e-8）と表への参照を足した（#89）

### Tests

* **py:** 公開前の検査で、著者の名前を書くと決めた行だけを許し、ほかの行の名前（手元のパスなど）は今までどおり止める（#74）

## 0.16.0 (2026-11-28)

issue #68: 同じ刻みのうちに効く従属電源 `vcvs`・`vccs`・`cccs`・`ccvs` とモデル形式 `0.10` を足し、形式 `0.10` 以上のモデルの `simulation.switching` の既定を `interpolated` にした。`0.1`〜`0.9` の既存モデルはそのまま読め、既定も `grid` のまま。

issue #69: 同じ形式 `0.10` で、`expression` に比較・論理の演算子と関数 `acos`・`asin`・`floor`・`ceil`・`round`・`trunc` を足した。古い版のモデルでは 6 つの名前を今までどおり信号名・変数名に使える。

### Features

* **model, core:** モデル形式 `0.10` を追加: 部品 `vcvs`（`control`・`output`・`gain_v_per_v`）、`vccs`（`transconductance_s`）、`cccs`（自分の測る口 `sense`・`gain_a_per_a`）、`ccvs`（`transresistance_ohm`）。修正節点法（Ho・Ruehli・Brennan 1975、Vlach・Singhal 1993）の書き込みで、利得は定数、単相。列は `I(<name>)` と、`cccs`・`ccvs` の `I(<name>.sense)`。`0.9` 以下での使用は `E102`。閉じた式との差は抵抗の回路で 1e-16 程度（許容 1e-12）、利得 1e5・1e6 の反転増幅器は 3 つの刻みで 3.3e-16（許容 1e-9）。同じ回路を 1 刻み遅れの `controlled_voltage_source`＋`gain` で組むと 1 刻みに −A·R_in/(R_in + R_f) = −9.09e3 倍で育ち、10 µs で 0.77 ms に E251。`vcvs`＋`cccs` の理想変圧器は `three_phase_ideal_transformer`・`transformer` とピークの 3.2e-13 以内（ダイオード整流は 1.1e-10、切り替えの時刻 9.0e-14 s 以内）（[crates/openkeito-core/tests/dependent_sources.rs](crates/openkeito-core/tests/dependent_sources.rs)、[crates/openkeito-core/tests/ideal_transformer.rs](crates/openkeito-core/tests/ideal_transformer.rs)）
* **model:** 診断 `E144`（従属電源の利得が式を特異にする: 利得 1 で自分の出力を測る `vcvs`、k1·k2 = 1 で互いを測る 2 つ、利得 1 で出力が自分の測る口に戻る `cccs` など。t = 0 の状態で、従属電源のある連結な組ごとに、コンダクタンスを乱数（固定の種）で 2 回置いた消去で見る。600 未知数まで）、`E145`（利得によらず特異: `vcvs` の出力と `cccs`・`ccvs` の測る口のループで、測った電流がループの `vcvs` の測る電圧を変えないもの（`cccs` が負荷だけに流す、電圧源が固定した節点を `vcvs` が測り `cccs` がほかの節点に流すなど。電流が回路に戻っても変えなければ E145）、電流源と制御の口にしかつながらない節点など。`E144` と出た組を利得も乱数で置いてもう一度消去し、それでも特異なら `E144` の代わりに出す。hint はループに小さな抵抗を、節点には gnd への抵抗を入れる）と `W144`（出力と測る口のループで、電流が利得でだけ決まるもの: `ccvs` の伝達抵抗（自分の測る口に並ぶ `ccvs` は r·I = 0）、または測った電流がループの `vcvs` の測る電圧を変えるもの（`vcvs` の出力に並ぶ `cccs` の出力が `vcvs` の測る節点に入れば I = −V/(β·R1)）。実行は終わる。600 未知数を超える組は消去で見ないので、利得によらず特異でも `W144` のまま実行の `E200` で止まり、hint がそう言う）を追加。`vcvs`・`ccvs` の出力と測る口は理想枝として E142・W142 に、`vccs`・`cccs` の出力は電流源として E143・W143 に入る。制御の口は何もつながない（E141）
* **model:** 形式 `0.10` 以上のモデルで `simulation.switching` を省くと `interpolated` になる（読んだときに `"interpolated"` を入れ、summary にも出る）。`0.9` 以下は `grid` のまま。0.10 で省いたモデルと `interpolated` を書いたモデル、0.9 で省いたモデルと `grid` を書いたモデルは、行とイベントがビット単位で同じ（[crates/openkeito-core/tests/switching.rs](crates/openkeito-core/tests/switching.rs)）
* **core:** 実行の E200 の hint に、特異になった部分の従属電源の名前と「利得 1（か 1 に近い）のループ」を足した
* **model:** `expression` に比較 `<`・`<=`・`>`・`>=`・`==`・`!=` と論理 `!`・`&&`・`||` を足した（形式 `0.10`、#69）。優先順位と結合は C（ISO/IEC 9899）と同じで、`^` は今までどおり単項より強い（`!x^2` = `!(x^2)`、`!x > 0` = `(!x) > 0`）。結果は真が 1、偽が +0。`!`・`&&`・`||` は 0 と −0 を偽とする。被演算子に NaN があれば NaN を返して E251 で止まり、`&&`・`||` は短絡せず両辺を計算する。括弧の無い比較の連鎖（`a < b < c`・`a == b == c`・`a < b == c`）と単独の `=`・`&`・`|` は E243（2 つ目の演算子の列を指し、hint は `(a < b) && (b < c)`）
* **model:** `expression` に関数 `acos`・`asin`（|x| > 1 は NaN で E251。新しい番号は作らず、E251 の hint に `min(max(x, -1), 1)` と「両辺とも計算するので値の側で守る」を足した）、`floor`・`ceil`・`trunc`・`round`（ちょうど 0.5 は 0 から遠い方。C の `round` と同じで `round(2.5)` = 3、`round(-0.5)` = −1）を足した（関数は 14 個から 20 個、形式 `0.10`、#69）。`mod`・`clamp`・`?:` は足していない（`floor`・`min`・`max` で書ける）
* **model:** 古い版（`0.9` 以下）のモデルで新しい演算子・関数を使うと E102（パスは `controls[i].expression ('>' at character 4)` のように、最初に使った演算子・関数と列）。6 つの関数の名前の予約は形式 `0.10` 以上のモデルだけで、`0.9` 以下のモデルでは `round` などを今までどおり信号名・変数名に使え、`round(x)` と書けば今までどおり「unknown function」の E243。`Expression::compile_for(version)` を足し（`compile` は今の版）、core はモデルの版でコンパイルする
* **examples, web:** 例 `examples/expression_logic.json`（正弦波 x が 0.3〜0.8 の帯にある間だけ `(x > 0.3) && (x < 0.8)` でスイッチを閉じる 100 V のチョッパ、`interpolated`）を足した（`web/examples.json` は 27 例）。WebAssembly とコマンドの差は 1.1e-16
* **web, examples:** 従属電源の図記号 4 種（2 トラック: 左に制御の口か測る口、右にひし形。電圧は + / −、電流は矢印。IEC 60617 の該当は公開の説明で確かめられず、教科書のひし形とした。記号 63 種）、図の上で測る口の電流を左（I0）、出力の電流を右（I1）に出す。例 `examples/dependent_sources.json`（反転増幅器、利得 −9.998900 との差 3.6e-15）と `examples/ideal_transformer_vcvs_cccs.json`（`vcvs`＋`cccs` の理想変圧器でダイオード整流）を足した（`web/examples.json` は 26 例）。WebAssembly とコマンドの差は 1.2e-12 と 1.6e-8（後者は `events.csv` の零に近い遮断電流。`result.csv` は 4.9e-13）

### Bug Fixes

* **py:** `openkeito.transition` がモデル形式の版を文字列で比べていた（`"0.10" < "0.5"` が真になり、制御のある `0.10` のモデルを `0.5` に下げる）のを、数の組の比較（`openkeito.convert.version_rank`）に直した。版は部品と制御が要るところまで上げ、下げない

### Documentation & Paper

* **docs:** `docs/model.md` の Expression（演算子の優先順位の表、真偽の値、NaN と短絡しないこと、関数 20 個と定義域、値が飛ぶ式の切り替えの時刻、版による名前の予約）、形式 `0.10` の説明、E251・E243 の説明、`docs/numerical-method.md`（先読みの段落: 比較の式は `comparator` と同じ）、`README.md`（形式の版、例の表）、`crates/openkeito-wasm/README.md`（`acos`・`asin` は最後の桁が違いうる、`floor` などは同じ、比較の境目の注意、差の表）、`web/README.md`（`web/dist` 54 ファイル・4.64 MB、27 例）、schema に出る `expression` の `inputs`・`expression` の説明（`0.10` で予約される名前、演算子の一覧への手がかり）（#69）
* **docs:** `docs/model.md`（Dependent sources の節、Loops、E142 の説明、形式 `0.10`、`simulation.switching` の既定、診断の表 E140–E145・W142–W144）、`docs/numerical-method.md`（Dependent sources の節: 書き込みの表、非対称な行列、検査、部分。文献に Vlach・Singhal を追加、Verification）、`README.md`（例の表）、`AGENTS.md`、`web/README.md`（記号の表、`web/dist` 53 ファイル・4.62 MB）、`crates/openkeito-wasm/README.md`（コマンドとの差）、`docs/performance.md`

### Tests & Performance

* **core, model:** 閉じた式（4 種、ポートが gnd に付かない回路も）、反転増幅器の刻みによらない利得、1 刻み遅れの版の増え方、RC の充電の次数、精密整流の零点、定常と scan、部分の分け方、理想変圧器 2 通りとの比較、検査とソルバの一致（E142・E143 と W142・W143・E200）、利得による特異（E144）と利得によらない特異（E145: `vcvs` の出力と `cccs`・`ccvs` の測る口、利得 0・0.5・1・2・−3。電流源と制御の口にしかつながらない節点）の区別、測った電流が戻るループ（W144 で閉じた式と 1.9e-16（許容 1e-12）、β = 0・k = 0 は E144）、600 未知数を超える組（W144 と実行の E200）のテストを足した。修正を外すと落ちることを 13 か所で確かめた
* v0.15.0 の例 24 件の CSV 57 ファイルと `validate` の文書がバイト単位で同じ。例 11 件の計算時間は 0.15.0 と −1.0〜+0.5 %（`docs/performance.md`）
* **model, cli:** `expression` の比較・論理と 6 関数のテストを足した（#69）: 優先順位（20 組の、括弧を省いた式と C の規則で括弧を補った式の命令の列が同じ）、比較の連鎖の E243 と列、単独の `=`・`&`・`|`、真理値表（6 つの比較と 2 つの論理を −1・−0・0・0.5・1・NaN の 36 組で、`!` を 6 つで、ビット単位）、短絡しないこと、`acos`・`asin` の閉じた値と定義域の端（±1 は有限、1 + 2⁻⁵² は NaN）、`floor`・`ceil`・`trunc`・`round` の ±0・±0.5・±1.5・±2.5・0.49999999999999994・2⁵² − 0.5・2⁵³（ビット単位）、版による E102 と名前の予約、`acos` の E251 と止まる前の 12 行。例 `expression_logic.json` は、同じゲートを `sign`・`abs` で書いた式、`comparator` 2 つと `product` で組んだものと、`grid`・`interpolated` の両方で `result.csv`・`events.csv` がバイト単位で同じ。`interpolated` の切り替えの時刻は asin(a)/ω などの閉じた式と 1e-12 s 以内（[crates/openkeito-cli/tests/expression_logic.rs](crates/openkeito-cli/tests/expression_logic.rs)、[crates/openkeito-model/tests/expression_logic.rs](crates/openkeito-model/tests/expression_logic.rs)）。直しを外すと落ちることを 10 か所で確かめた
* v0.15.0 の例 24 件の CSV 57 ファイルと、#70 をマージした時点の main の例 26 件の CSV 61 ファイルが、#69 のあとでも `validate` の文書とともにバイト単位で同じ。式を使う例 `expression_control.json`（100 万刻みに延ばし、1 つの P コアに固定して交互に 15 回の中央値を 3 組）の計算時間は 0.15.0 と −0.7〜+0.4 %（#69）

## 0.15.0 (2026-11-27)

M11 段 2（#53〜#55 系統連系の試験）: SCR・X/R からの系統の等価と外乱、応答の指標、要件ファイルから試験一式を batch で回して出典付きのしきい値で合否を出す道具を Python パッケージに足した。あわせて `interpolated` で刻みより狭いパルスが落ちる件（#48 の 25 µs）を直した。モデル形式（`0.9`）は変えておらず、v0.14.0 の例 24 件の実行結果 CSV（57 ファイル）は 0.14.0 とバイト単位で同じ（例に刻みの中で始まって終わるパルスは無い）。

### Features

* **py:** `openkeito.gridtest` を追加: `GridEquivalent`（定格・SCR・X/R から |Z| = V²/(SCR·S)、R = |Z|/√(1 + (X/R)²) の `coupled_rl` と電源）、`attach`（被試験の設備を連系点につなぎ、その運転点から電源の内部電圧 E = V − Z·I を決めて定常から始める）、外乱 `VoltageStep`・`PhaseJump`・`FrequencyStep`・`FrequencyRamp`（`three_phase_controlled_source` を形式 0.5 の制御ブロックで 1 刻み先に書く。形式 0.5 より古い設備は `ValueError` で断り、版は変えない。外乱が故障だけなら 0.3 で足りる）と連系点の `Fault`（抵抗、または残る電圧から決める）。インピーダンスは手計算と 1e-12、開放端の位相跳躍 ±20°・±40° は DFT で 1e-12°、1 Hz/s のランプと 0.5 Hz のステップの周波数は 1.2e-10 Hz、変換器をつないだ定常は SCR 10・3・1.2 で 2.4e-5 pu 以内（#53、[python/tests/test_gridtest.py](python/tests/test_gridtest.py)）
* **py:** `openkeito.metrics` を追加: 整数周期の DFT による phasor と対称分（各行の窓も）、三相の瞬時 P・Q、ステップ応答（立ち上がり・遅れ・整定・行き過ぎ・定常偏差）、TOV の最大値と継続時間、電圧-時間の包絡からの外れ、THD と各次、2 つの波形の差（窓ごと）。10 % にも届かない立ち上がりは inf、有限でない目標・許容・初期値は `ValueError`。1 次遅れの立ち上がり τ·ln 9・整定 τ·ln 50 が 1 刻み以内、2 次系の行き過ぎ 1e-3、高調波・THD・対称分 1e-9（#54、[python/tests/test_metrics.py](python/tests/test_metrics.py)）
* **py:** `openkeito.requirements` と要件ファイル（`"format": "openkeito-requirements"`、`"version": "0.1"`）を追加: SCR の値 × 外乱のケースを作って `run_batch` で回し、指標と上下限と出典（`kind: document` の文書名・版・条文、または `kind: user` の注記）でケースごとに合否を出し、外れた指標・値・しきい値・出典を `suite.csv`・`suite.json` に書く。run が完了しないケースと `fail_on_warnings` の警告（例: W290）のケースも不合格。出典の無いしきい値は検証でエラー（E515）。母線の正相電圧（1 周期の DFT）を外乱前 1 周期の平均 `pre` で判定する指標（`pre` を目標にする `settling_time`、`rise_time`、`overshoot`）が掛かる外乱は 2 周期目より後に始める（E512。ほかの指標は 1 周期目の後から判定できる）、母線の `thd` は E514、設備に無い母線・列は E517（名前の「.」は設備の名前で分ける: `I(inv.PV1.a)` は部品 `inv.PV1` の電流。設備の節点の列 `V(n1.x.b)` は母線と読まない）。値を出せない判定（窓に有限の値が無い）はそのケースだけを理由付きで不合格にする。既知の制約: 1 周期が刻みで割り切れない `time_step_s`（50 Hz で 3e-5 s など）では母線の判定と `thd` がどのケースも理由付きの「cannot be evaluated」になり、検証では見つからない。診断 E510〜E517 を追加。OpenKeito はグリッドコードのしきい値を同梱しない（#55、[python/tests/test_requirements.py](python/tests/test_requirements.py)）
* **examples:** `examples/grid_test/requirements.json`（と設備 `converter_device.json`）: SCR {10, 5, 3, 2, 1.5, 1.2} × {三相故障 150 ms、位相跳躍 +30°、電圧ステップ −10 %} の 18 ケース。表は `jobs` 8 と 1 でバイト単位で同じ。17 ケースが合格し、SCR 1.2 の電圧ステップは有効電力が 0.63 pu に止まって不合格。しきい値はすべて例の値（`kind: user`）

### Bug Fixes

* **core:** `interpolated` で、区間の終わりの preview に切り替えが見えないときは区間の中の `triangle_wave` の頂点（最小・最大）でも preview を見て、切り替えがあれば区間の始めから頂点までの二分探索で時刻を置くようにした。刻みの中で始まって終わるパルスは搬送波の頂点で最も広いので、そこで見つかる。三相 PWM インバータ（変調率 0.89、最も狭いパルス 22.4 µs）の 25 µs は、25 ms で 1149 イベントのうち 1135 → 1147（10・20 µs と同じ）、60 ms では 2705 → 2739、搬送波 1 周期平均の最大差は 5.5 A → 1.3e-2 A（デッドタイム 2 µs で 6.0 A → 1.6e-2 A）、基本波の振幅 1.0e-2 → 6.2e-5、位相 2.7° → 9.4e-4°。20 → 25 µs の誤差の比は 1.35・1.52（2 次なら 1.56）。PI 電流制御でリプルが作る狭いパルスも見つかり、20 µs の平均の差は 3.3 A → 1.2 A、振幅 1.2 % → 0.83 %、位相 0.51° → 0.39°、イベント 2553 → 2673（基準 2679）。変調率固定の 0.5〜20 µs と `grid` の結果は変わらない。終わりで切り替えが見える区間は今までどおりで、区間の中で 3 回切り替わるもの、`triangle_wave` 以外の搬送波のパルスは対象外（[docs/numerical-method.md](docs/numerical-method.md#switching-instants-within-a-step)、[crates/openkeito-core/tests/pwm_inverter.rs](crates/openkeito-core/tests/pwm_inverter.rs)）

### Documentation & Paper

* **paper:** `paper/figures/grid_tests.py`（18 ケースの有効電力の応答と判定の表、PLL 80 Hz の不安定な変換器）を `paper/make.py` と [python/tests/test_paper_figures.py](python/tests/test_paper_figures.py) に追加
* **docs:** `docs/python.md`（Grid-connection tests、Response metrics、Requirement files）、`docs/model.md`（診断 E510〜E517 の行）、`README.md`・`AGENTS.md`・`paper/README.md` を更新。`docs/numerical-method.md`（刻みの中の頂点の preview、PWM インバータの 25 µs と PI 電流制御の数字）、`docs/performance.md`（頂点を見ても計算時間は変わらない）、`docs/model.md`（`thyristor` のゲートのパルス）、`paper/README.md`・`paper/figures/pwm_accuracy.py`（25 µs の数字）を直した

## 0.14.0 (2026-11-27)

M11 段 1（#49 サイリスタ、#48 三相 PWM インバータの大きい刻みの精度の記録、#51 の着手前の計測）: ゲートで点弧し電流零点で消弧する部品 `thyristor` とモデル形式 `0.9` を足し、三相 2 レベル PWM インバータの刻みごとの誤差と、インバータ 8 台の系統の 1 刻みの時間を記録した。`0.1`〜`0.8` の既存モデルはそのまま読め、v0.13.0 の例 23 件の実行結果 CSV（55 ファイル）は 0.13.0 とバイト単位で同じ。

### Features

* **model, core:** モデル形式 `0.9` を追加: 部品 `thyristor`（`nodes` は [アノード, カソード]、`gate`、ダイオードと同じ 2 値抵抗と既定値）。ダイオードの状態決定に「ゲートが点弧している（≥ 0.5）ときだけ順方向で導通に替わる」条件を足し、消弧はダイオードと同じ。`interpolated` ではゲートが点弧し始める・やめる時刻を preview と二分探索で刻みの中に置く。`0.8` 以下での使用は `E102`。6 パルス位相制御変換器のテスト（Mohan ほか 6 章の式）で α = 15・30・60・150° の平均直流電圧の相対誤差 1.3e-4 以内、重なりの時間の差 0.48 µs 以内、点弧時刻の差 7e-18 s（[crates/openkeito-core/tests/thyristor.rs](crates/openkeito-core/tests/thyristor.rs)）
* **web, examples:** サイリスタの図記号（IEC 60617 の逆阻止三端子サイリスタ、カソード側ゲート。記号 59 種）とダイオードと同じ off/on の状態表示、例 `examples/thyristor_rectifier.json`（α = 30°、平均 452.7 V、教科書 452.8 V。`web/examples.json` は 24 例）を追加

### Bug Fixes

* **core:** t = 0 で制御を最初に評価する前の（捨てる）解の最大電圧・電流をダイオードのしきい値（ピークの 1e-6）に数えないようにした（点弧前のサイリスタが阻止した電圧でしきい値が 17 V になっていた。既存の例の結果は変わらない）
* **core:** 逆電圧のサイリスタにゲートが点弧し始めた（やめた）とき、零点の関数の区間の始めの値を取り直すようにした（刻みの中の時刻でも格子点でも）。取り直さないと始めの値が点弧前のまま残り、同じ刻みに電圧の零点があると台形則では零点が格子点に置かれていた（100 V・50 Hz、10 Ω、30 µs で 20.000 ms の点弧が 20.010 ms。2S-DIRK は段の値から置けていた）。テスト 2 件（点弧が零点 20 ms から 3.3e-11 s 以内、順電圧になる前にゲートが切れると導通しない）を追加

### Tests & Performance

* **core:** 三相 2 レベル PWM インバータ（`controlled_switch` 6 個と逆並列 `diode` 6 個、搬送波 2450 Hz、変調率 0.89 固定と dq の PI 電流制御、デッドタイム 0・2 µs）を 1〜25 µs で解き、0.25 µs の `interpolated` と比べるテストを追加。変調率固定・`interpolated`・20 µs で搬送波 1 周期平均の最大差は定格ピーク比 1.0e-4、基本波の振幅 6.5e-5〜8.7e-5、位相 9e-4〜1.0e-3°（`grid` 20 µs は 0.14・0.11・5.0°）。25 µs は最も狭いパルス 22.4 µs が見えず誤差が跳ぶ（ふだんのテストで 25 ms の 1149 イベントのうち 14 個が落ちることを確かめる）。PI 電流制御は格子点の標本化で 1 次（20 µs で振幅 1.2 %、位相 0.51°）（[crates/openkeito-core/tests/pwm_inverter.rs](crates/openkeito-core/tests/pwm_inverter.rs)）
* **core:** `benchmark.rs` に `pwm_inverters_per_step`（インバータ 8 台を `bergeron_line` で輪につないだ系統の 1 刻みの時間）と `RunStats::steps_solved_by_parts`（summary には出さない）を追加。`interpolated` では部分ごとに解けた刻みが 0 %、`grid` でも 7〜27 % で、スレッドを増やしても速くならない（#51 の着手前の計測）

### Documentation & Paper

* **paper:** `paper/figures/pwm_accuracy.py`（刻みごとの誤差と 20 µs の波形）と `paper/figures/thyristor_rectifier.py`（α ごとの平均直流電圧の誤差と `grid` の 1 次の誤差）を `paper/make.py` と [python/tests/test_paper_figures.py](python/tests/test_paper_figures.py) に追加
* **docs:** `docs/model.md`（形式 `0.9`、`thyristor`）、`docs/numerical-method.md`（サイリスタ、大きい刻みの三相 PWM インバータ）、`docs/performance.md`（PWM インバータの計算時間、8 台の系統）、`README.md`・`web/README.md`・`paper/README.md`・`AGENTS.md` を更新

## 0.13.0 (2026-11-25)

M10 段 2〜4（AI 制御用 Python コールバック口、結果不変ホットパス整理、ONNX 設計・OpenEMT 比較計画・RMS 設計整理、および M8 残課題・論文連携図表の整備）: `openkeito.run` から Python の制御関数を毎ステップ／指定の制御周期で呼べる外部制御インターフェースと診断 `E252` を追加し、既存結果を変えないホットパス整理と制御負荷計測、`paper/` の検証図表、Firefox 動作確認および IEC 60617 チェックリスト 58 種更新をまとめた。モデル形式の版は `0.8` のまま、`0.1`〜`0.8` の既存モデルはそのまま読め、v0.12.0 の例 23 件の実行結果 CSV（55 ファイル）は 0.12.0 とバイト単位で同じ。

### Features

* **py, cli, core:** Python コールバック制御口を追加: `Simulator::run_with_controller` / `run_with_stats_and_controller`、`Controls::evaluate_with_overrides` / `evaluate_preview_state`、`openkeito_cli::run_loaded_with_controller`、`openkeito.run(..., controller=..., control_period_s=..., control_interval_steps=...)` を追加し、`t = 0` および指定の制御更新周期で最新計測値・出力値・信号値を渡して返却された信号上書きをゼロ次ホールドで保持しつつ同一格子点の後段ブロックおよび `interpolated` の `preview` に反映する。不正引数・コールバック例外・未知信号・非有限値の安全停止（途中行保持・診断 `E252`）を実装し、`controller` 未使用時の通常経路への影響をゼロに抑えた（[python/tests/test_ai_control.py](python/tests/test_ai_control.py)）
* **core:** ゼロオーバーヘッド制御計算時間計測口（`Timing::control_s`、`Simulator::with_detail_timing`、`OPENKEITO_DETAIL_TIMING=1`）とクリーンルーム 5 部分基準ケース（`control_breakdown_and_threads`）を追加（C12 数値振動係数単体試験も `analytic.rs` に追加）

### Performance

* **core:** 既存出力のビット一致を保ったまま、`PartRun::stage` の毎段 `moved` 動的配列確保の廃止（`bool` 追跡＋`#[cold]` 失敗収集分離）、`SynchronousMachine` 3 相 `(sin, cos)` 一括キャッシュ・`reduced(stage.alpha)` 共有、`Sum` / `Product` の 4 入力以内インライン配列保持を適用（[docs/performance.md](docs/performance.md)）

### Documentation, Web & Paper

* **paper:** `paper/figures/ieee39_diagram.py`、`paper/figures/expression_control.py`、`paper/figures/ai_control.py` を `paper/make.py` と [python/tests/test_paper_figures.py](python/tests/test_paper_figures.py) に追加
* **docs, web:** `docs/{model,performance,python}.md`、`web/README.md`（Firefox 動作確認記録）を更新

## 0.12.0 (2026-11-25)

M10 段 1（形式 `"0.8"` の数式制御ブロック `expression` の先行公開）: 任意の代数式・初等関数式を文字列で記述できる制御ブロック `expression`（1 入力・複数入力、`variables` 別名マップ、位置変数 `u0, u1`）と、外部クレートを増やさない純 Rust の式パーサ・事前コンパイル済み評価器、式内位置・`hint` 付き診断 `E243`、ブラウザ UI の図記号・フォーム編集、自己完結例 `examples/expression_control.json` を追加。モデル形式の版を `0.8` に上げ、`0.1`〜`0.7` の既存モデルはそのまま読め、v0.11.0 の例 22 件の実行結果 CSV（53 ファイル）は 0.11.0 とバイト単位で同じ。

### Features

* **model, core:** モデル形式 `0.8` を追加: 数式制御ブロック `expression`（`inputs`、`variables` 別名マップ、位置変数 `u0, u1`、定数 `pi, e`、右結合 `^`、14 関数 `sin`/`cos`/`tan`/`atan`/`atan2`/`abs`/`sqrt`/`exp`/`ln`/`sign`/`min`/`max`/`hypot`/`pow`）、外部クレートを使わない再帰下降パーサと事前コンパイル済み評価器（`interpolated` 用 `preview` 対応）、構文誤り・未定義変数/関数・引数数誤りの式内位置・`hint` 付き診断 `E243`、直達ループ `E171`、非有限値停止 `E251`、旧形式 `"0.7"` 以下での使用拒否 `E102` を追加
* **examples, web:** `examples/expression_control.json` を追加（`web/examples.json`・`README.md` 登録）し、`web/src/{symbols,inspector,inspector_panel}.js` に `CONTROL.expression` 記号（カタログ 58 種）と `variables`（`additionalProperties`）入力・`E243` 診断紐付け、`web/tests/expression.test.mjs` を追加

### Documentation & Release

* **docs:** `docs/model.md`（形式 `0.8`、`expression` の構文・演算子優先順位・関数一覧・`E243`）・`docs/numerical-method.md`・`README.md`・`web/README.md`・`AGENTS.md`・`CITATION.cff` を更新
* **chore:** 公開リポジトリ向けの URL・`.zenodo.json`・DOI バッジ・Windows CI 設定を更新（`release/public-prep`）

## 0.11.0 (2026-11-24)

M9 (形式 `"0.7"` の制御ブロック拡張・部品単位定常除外・WECC 汎用 IBR 例と検証材料): 1 次元折れ線テーブルブロック `piecewise_linear`、`lag`・`pi`・`limiter`・`integrator` の上下限への信号名指定、`pi` のアンチワインドアップ方式 `"anti_windup"`（`"conditional"` | `"state"`）、部品単位の定常初期化除外 `"initialization": "exclude"` と接続・直列要素の診断（`E183`・`W185`）、自己完結の WECC 汎用 IBR 例（`examples/wecc_ibr.json`）、および公開用の論文図表・検証テストを追加。モデル形式の版を `0.7` に上げ、`0.1`〜`0.6` の既存モデルはそのまま読め、既存の例 21 件の実行結果 CSV（50 ファイル）は 0.10.0 とバイト単位で同じ。

### Features

* **model, core:** モデル形式 `0.7` を追加: 区分線形補間（範囲外端値保持）の `piecewise_linear`（誤った配列・非単調は `E242`、非有限は `E251`）、`integrator`・`lag`・`pi`・`limiter` の上限・下限に定数または信号名を取れる `LimitValue`（`min_signal`/`max_signal` 相当、制限信号のループは `E171`、`wrap: true` 併用は `E132`）と非ワインドアップ処理、`t = 0` での初期状態の `[min, max]` クランプを追加
* **model, core:** `pi` ブロックに `"anti_windup"`（既定 `"conditional"` の条件付き積分、または IEEE Std 421.5 型の状態制限積分 `"state"`）を追加
* **model, core:** 全 26 種の回路部品に `"initialization": "exclude"`（既定 `"include"`）を追加。除外部品は定常フェーザ解から外し、時間領域のゼロ初期状態（`t = 0+`）から開始する。残余回路の全除外・接地欠落・電圧未保持は `E183` で拒否し、直列・多端子部品への誤適用には警告 `W185` を出す
* **examples, web:** `REPCA1` / `REECA1` / `REGCA1` 構成を `piecewise_linear` と可変上下限で組んだ自己完結モデル `examples/wecc_ibr.json` を追加し、`web/examples.json`・`web/src/{symbols,inspector,inspector_panel}.js` に `CONTROL.piecewise_linear` 記号と形式 `0.7` 入力欄を追加

### Documentation & Paper

* **paper:** `paper/figures/controls_v07.py`（`piecewise_linear`、動的上下限での 2 次収束、`pi` の `"anti_windup"` 比較、`"initialization": "exclude"` の解析解・明示ブロック構成との照合）および `paper/figures/wecc_ibr.py`（`examples/wecc_ibr.json` の定常・事故応答・復帰図）と `python/tests/test_paper_figures.py` の検査を追加
* **docs:** `docs/model.md`（形式 `0.7`、`piecewise_linear`、信号上下限、`anti_windup`、`"initialization": "exclude"`、`E183`・`W185`・`E242`）、`docs/numerical-method.md`（非ワインドアップ積分と 2 方式の差、定常除外の行列処理）、`docs/python.md`・`README.md`・`paper/README.md`・`CITATION.cff` を更新

## 0.10.0 (2026-11-24)

M8 (#26 実用 GUI 拡充と #41 公開準備の下ごしらえ): 回路図と連動する構造化編集・ドラッグ配置と配置サイドカー、電圧・電流の大きさ色分けと三相詳細展開、一括実行結果の遅延読込・重ね波形比較ビュー、キーボード・クロスブラウザ改善、および公開マニフェスト検査・サードパーティライセンス一覧・`--remap-path-prefix` ビルド設定を追加。モデル形式の版は `0.6` のまま、`0.1`〜`0.6` の既存モデルはそのまま読め、既存の例 21 件の結果（50 CSV ファイル）は 0.9.0 とバイト単位で同じ。

### Features

* **web, py:** 配置サイドカー形式 `openkeito-layout` `0.1`（`web/src/layout_sidecar.js`、`python/openkeito/layout.py` の座標・pandapower からの生成、自動配置への統合）と、図・JSON 往復編集、Undo/Redo、全 56 種のカタログ入力補助、`validate` / `E001` 診断マッピング、3 px しきい値のドラッグ移動、サイドカー JSON の入出力と `localStorage` 保存を備えた構造化編集パネル（`web/src/inspector.js`・`web/src/inspector_panel.js`）を追加
* **web:** 三相母線の空間ベクトル大きさ・単相の直前 1 周期最大値による電圧（基準ピークの 0.45・0.9・1.1 倍）および電流（最大の 0.15・0.5・0.85 倍）の大きさ色分け（`web/src/overlay.js`、`render.js` の `data-heat`）と上限 400 部品の三相詳細展開（`web/src/layout.js` の `expandThreePhase`）を追加
* **web:** `openkeito batch` の出力フォルダを読み込み、初読時は `batch-summary.json`・`batch-metrics.csv` のみを展開して個別ケース `result.csv` を選択時に遅延読込する一括実行ビュー・フィルタ/ソート・複数ケース重ね描き比較を追加（`web/src/batch.js`・`web/src/batch_view.js`）
* **cli, py:** `openkeito batch` と Python `run_batch` が各有効ケースの出力フォルダ（`<dir>/<case>/model.json`）にモデルの写しを書き出すように変更（書込失敗時は警告 `W300`、既存の出力 CSV と並列ビット一致は不変）

### Bug Fixes

* **web:** 部品・ブロックへの `focusable="true"` 付与と `:focus-visible` 輪郭、`.diagram-view` からの Enter / 矢印キー移動、`setPointerCapture` や狭い画面幅（390 px）での折り返し・タッチ操作などキーボード・クロスブラウザの挙動を改善（`web/src/render.js`・`web/src/diagram.js`・`web/src/chart.js`・`web/style.css`）

### Build & Documentation

* Rust 外部クレート 133 件の `THIRD-PARTY-LICENSES` 生成・検証（`scripts/generate_licenses.py`）、CI（`.github/workflows/ci.yml`）の `--remap-path-prefix` と厳格マニフェスト検証を追加
* 公開向け整理として `docs/performance.md` から外部解析ソフトとの比較節を削除し、`docs/numerical-method.md`・`crates/openkeito-core/tests/steady_state.rs` の 2S-DIRK 誤差記述から固有製品名・ローカル比較表現を削除、`README.md`・`web/README.md`・`docs/model.md`・`docs/python.md`・`AGENTS.md`・`CITATION.cff` を更新

## 0.9.0 (2026-11-23)

M7: 読み込み誤り (`E001`) の一括返却、1 本の推移での停止機再並列と変圧器タップ切替、YNyn6 変圧器の零相符号反転、および Linux での MCP 出力リンク拒否メッセージ修正。モデル形式の版を `0.6` に上げ、`0.1`〜`0.5` の既存モデルはそのまま読め、既存の例 21 件の結果は変わらない。

### Features

* **model:** `read.rs` を追加し、JSON をいったん `serde_json::Value` に読み、構文誤りを除いた重複キーと各セクション・要素（`simulation`・`components[i]`・`controls[i]`・`outputs[i]`・`frequency_scan`）の `E001` を一括で返すように変更。`Diagnostic` に `path`（`line X column Y`）に加えて `json_path` と `at <json_path>` を追加
* **model, core:** モデル形式 `0.6` を追加: `transformer`・`three_phase_transformer`・`three_phase_ideal_transformer` に `tap_changes`、`coupled_rl` に `impedance_changes`、`three_phase_ideal_transformer` に `zero_sequence_inverted` を追加。高圧側タップ変更時に線形・飽和磁化枝の鎖交磁束/ターンを連続に保ち、時刻ごとのステップ切り替えを `events.csv` に `step` として記録
* **py (powsybl):** 両側が既知の `Y_GROUNDED` で時計数 6 (YNyn6) の 2 巻線・3 巻線変圧器に `zero_sequence_inverted: true` を設定して零相の符号を反転し、零相の仮定警告を外した（結線不明または時計数 0・6 以外の警告は維持）
* **py (transition):** 1 本でつなぐ推移で、変圧器タップ位置・直列インピーダンスの時刻指定切替（`tap_changes`・`impedance_changes`）に対応。また停止して遮断器を開いた同期機の再並列を、停止中の `abc_to_dq0` による系統母線電圧・位相追従と投入後への無衝撃切替で実現（`governor` または `exciter` が無い機の再並列は `E700` と案内付き `ConversionError` で拒否）

### Bug Fixes

* **mcp:** `query_results`（`python/openkeito/mcp_server.py`）が `out` 配下の結果ファイルのリンクを検証する際に、解決用のフルパスではなく利用者が渡した引数の名前（`out`）を拒否メッセージに表示するように修正（Linux で `test_links_inside_an_output_directory_are_refused` が文字列差で落ちる問題を解消）

### Documentation

* `docs/model.md`（形式 `0.6`、`E001` 一括返却・`json_path`・重複キー、`E700`）、`docs/python.md`（YNyn6、再並列・タップ切替）、`docs/numerical-method.md`、`README.md`、`CITATION.cff` を更新

## 0.8.0 (2026-11-23)

M6 (回路の図): モデルの接続を機械可読に出す `topology` (CLI・WebAssembly・Python・MCP) と、ブラウザのページで回路図・制御の
ブロック線図を描いて JSON・診断・実行結果と連動させる表示。モデル形式の版は `0.5` のまま。既存の例 21 件の `result.csv`・
`events.csv`・`phasors.csv` は、0.7.0 とバイト単位で同じ。

### Features

* **model, core, cli:** モデルの接続 (部品と端子・ノード・母線・制御ブロック・信号・診断の対象) を JSON で返す
  `openkeito topology <model> [--out <dir>]` を追加
* **wasm, py, mcp:** WebAssembly の `topology(text)`、Python の `openkeito.topology(model)`、MCP サーバーの
  `get_topology` を追加
* **web:** モデルの回路図 (単相は回路図、三相は単線結線図、IEC 60617 の記号 56 種) と制御のブロック線図を描く
  `Diagram` タブ、図 ↔ JSON の相互選択と診断の印、実行結果の重ね描き (波形のカーソルと連動する値、イベント時刻に合わせた
  スイッチ・ダイオード・故障の状態、部品から波形への列追加)、長い名前の折り返しと全体の概観を追加

### Documentation

* `docs/model.md` (Topology と `result.columns` の `kind`・`target`)、`docs/python.md`、`docs/mcp.md`、`web/README.md`、
  `crates/openkeito-wasm/README.md`、`README.md`、`AGENTS.md`、`CONTRIBUTING.md` を更新

## 0.7.0 (2026-11-23)

M4・M5 のレビューで見つかった不具合の修正 (#33〜#37)、リファクタリング (#20)、および推移の計算時間の見積もりと途中の整定不足の
警告。モデル形式の版は `0.5` のまま。既存の例 21 件の `result.csv` と `events.csv` は、0.6.0 とバイト単位で同じ。

結果や出力の形が変わるもの:

- `interpolated` で、分布定数線路 (`bergeron_line`) とダイオード (または格子点に寄せられたゲート時刻) を同時に持つモデルの、
  格子点での動作に続く刻みの解 (#33)。
- 開いた理想スイッチや動作していない故障などの理想枝の電流がつながるノードを、大きいインダクタンス ($L > 10^7 h$) や小さい
  コンダクタンス ($G < 10^{-13}\text{ S}$) だけで支えたモデルが、$t = 0^+$ の E200 や定常解の E203 で止まらずに完了する (#34)。
  既に完了していたモデルの結果と条件数の見積もりはビット単位で変わらない。
- `bus_voltage` と `node_voltage` で同じ名前の列ができるモデルが E155 で、極端な素子値で段の係数が有限でなくなるモデルが
  E130 で、重複キーを持つインラインの一括実行モデルが E001 で拒まれる (#35)。
- 失敗した `openkeito batch` の JSON 文書のキーが `model` から `batch` (および `"command": "batch"`) になり、`openkeito run`・
  `scan` に一括実行や計画値のファイルを渡したときの診断が E001 から E300 (wasm は E600) になった (#35)。
- `--force` で不正なモデルを `run`・`scan` に渡したとき、出力フォルダの古い結果ファイル (`summary.json`・`result.csv` など) を
  消す (#35)。
- Python の推移の計算で、正弦波の電源が残らない系統 (`ext_grid` と負荷・枝だけ) が 0 からではなく潮流の定常状態から始まる。
  PowSyBl で初めの時刻に電圧の無い母線があとの時刻に生きる推移、電圧階級が混ざった系統で枝を開閉する推移、PowSyBl で対地
  アドミタンスを持つ枝を開閉する推移のモデルが直った (#36)。
- PowSyBl・pandapower の変換で、有効電力 (またはコンダクタンス) が負で無効電力が 0 でない負荷・対地アドミタンスは、無効電力の
  分を定インピーダンスとして残し、負の有効電力の分だけを電流源にする (IEEE 118 の母線 VL87 の波形の角度差が 2.4e-2° から
  4.0e-3° の 2 次精度に改善) (#36)。
- `TransitionRun.time_rows` の各行に `settled` が加わり、途中の時刻の整定が足りないときに警告が出る (#36)。

### Features

* **py:** 推移の計算の長さと実時間の見積もり (`openkeito.transition.estimate`、`Transition.estimate`、MCP `run_transitions` の
  `estimate_only`・`max_wall_s`) と、途中の時刻の整定不足の警告 (`settled`) (#36)
* **py:** `openkeito.run` にスレッド数の指定 `threads` を追加 (#35)

### Bug Fixes

* **core:** `interpolated` で、格子点での動作のあとの試しの解に `floor(t/h)` から作った刻みの終わりを渡していたため、格子点の
  1〜8 % で分布定数線路に長さ 0 の区間を渡して第 1 段の履歴位置がずれていたのを修正。制御ループで NaN が出たときに即座に抜けて
  E251 を返し、$t = 0^+$ の段を `Stage::is_initial` で判定する (#33)
* **core:** 密・疎の LU の特異判定に列の尺度を入れ、理想枝の電流の ±1 と同じ行にある小さいコンダクタンスが特異と誤判定されるのを
  修正 (#34)
* **model:** `bus_voltage` と `node_voltage` の列名の重複を E155 で検出し、インラインの一括実行モデルを `RawValue` で保持して
  重複キーを E001 で検出し、非有限の段係数になる極端な素子値を E130 で検出し、診断の連続空白 (11 か所) と `untagged` 型・E001 の
  hint を改善 (#35)
* **cli:** 標準出力のパイプが閉じたときに `BrokenPipe` でパニックしないようにし、`--force` で検証に失敗したときも古い結果ファイルを
  消し、`run`・`scan` に一括実行・計画値ファイルを渡したときに E300 (wasm は E600) を返し、失敗した `batch` の JSON キーを `batch` に
  そろえた (#35)
* **py:** 正弦波の電源が残らない推移の 0 A 周波数基準、PowSyBl の後から生きる母線の名前付け替えの衝突、開閉枝の端の 1 W 抵抗の
  定格電圧、開閉枝の対地アドミタンスの位置、負の有効電力と無効電力の分離、CGMES 境界線路の `b0ch`・`g0ch` と `urn:uuid:` の id、
  `machine_parameters` の `generator/<id>` 指定と未知キーの検査を修正 (#36)
* **mcp:** pandapower JSON の `_class` の検査、CGMES XML の DTD 拒否、`run_time_slices` の変換警告の返却、`jobs` の範囲検査を修正 (#36)
* **web:** `build.mjs --out` の削除保護と別ドライブ対応、Worker 読み込み失敗時の表示、実行中の例の切り替え、壊れた URL ハッシュと
  `hashchange`、`formatValue(null)`・ほぼ一定の列の目盛り・空白 CSV セル・日本語を含む行の `locate` を修正し、`decimate` の単体テストを
  追加 (#37)

### Performance Improvements

* **core:** 出力の行を 256 行ずつためて書き出し、時計の計測を 256 行に 1 組に削減 (降圧チョッパで 166 → 142 ns/刻み、整流器で
  157 → 132 ns/刻み) (#20)

### Refactoring・Documentation・CI

* **core:** 分割判定とソルバの重複を整理し、残っていた 6 つのテストファイルの実行補助を `tests/common` に統合 (#20)
* **model, cli, py, web, paper:** `validate.rs` (W240・Union-Find)・カタログの `name`、CLI の失敗文書の外枠、`transition.py` の
  組み立てと `make_transitions`、`web/src` と `paper/` の重複を整理 (#20, #36, #37)
* **docs, ci:** `docs/numerical-method.md`・`docs/model.md`・`docs/python.md`・`docs/mcp.md`・`paper/README.md`・`crates/openkeito-cli/README.md`
  を更新し、CI の Python ジョブに `paper` と `permissions: contents: read` を追加 (#37)

## 0.6.0 (2026-11-22)

M5: WebAssembly のモジュールとブラウザのページ、PSS と 3 時刻以上の推移、MCP サーバーのルート、M4 から残った宿題、
公開に向けた文書とメタデータ、論文の図表を再現するスクリプト。モデル形式の版は `0.5` のまま。

結果や出力の形が変わるもの:

- 不正なモデルの文書 (`validate`・`run`・`scan`・`batch`、wasm、Python、MCP) で、`errors` はエラーだけになり、`warnings` が
  必ずある。これまでは警告が `errors` に混ざり、`warnings` のキーが無かった。Python の `OpenKeitoError.diagnostics` は
  エラーだけになり、`warnings` が増えた。
- 読み込みの誤り (E001) の `path` が誤った名前・値そのものの位置になり、`message` から「at line N column M」が外れ、`hint` が
  実際の値から作られる。
- これまで検証を通っていたモデルの一部が E139 で拒まれる (実行が使う段の係数の全部でピボットを見る。多くは、実行すれば
  E204 で止まっていたモデル)。`frequency_scan` とダイオード・制御スイッチのあるモデルは、`validate`・`run` でも W192 が出る。
- `interpolated` で、同じ時刻に開いて閉じたダイオードの 2 件が `events.csv` に残らない (`result.csv` は変わらない)。
- 推移の計算 (`transition`・`run_transitions`) は、既定で同期機に PSS を付け、定格の無い発電機の定格を全部の時刻から決める。
  `pss=False` で PSS は付かない。時間断面の計算は変わらない。
- PowSyBl の変換で、時計数が 0 でない変圧器があると警告が 1 つ増える。CGMES 3.0 の同期機の `r0`・`x0`・`r2`・`x2` を
  Ω として読む。
- 既存の例の `result.csv` と `events.csv` は、0.5.0 とバイト単位で同じ。

### ⚠ BREAKING CHANGES

* **mcp:** `openkeito-mcp` は、ルート (既定は起動時の作業フォルダ) の外のパスを断る。相対パスはルートからの相対になった。
  外のファイルを使うには、`--root <フォルダ>` か環境変数 `OPENKEITO_MCP_ROOT` でルートを替えるか、`--allow-any-path` を
  付けて起動する
* **cli:** 不正なモデルの文書の `errors` から警告が外れ、`warnings` に入る
* **cli:** ライブラリのコマンドと `batch` は feature `native` (既定で有効) に移った。`default-features = false` で使うと
  無くなる

### Features

* **wasm:** クレート `openkeito-wasm` (wasm32-unknown-unknown、単一スレッド。`validate`・`run`・`scan`・`schema`・
  `components` を JSON の文字列で受けて返す。一括実行のファイルは E600) と、Node でネイティブと比べるテスト
* **web:** ブラウザでソルバを動かすページ `web/` (例の実行と波形、モデルの編集と診断、周波数スキャン。Cloudflare Pages の
  手順つき)
* **cli:** ファイルを使わない実行 `run_texts`・`scan_texts`
* **py:** PowSyBl の変換で、変圧器の時計数をモデルで回せる (`phase_angle_clocks="rotate"`。既定は `ignore`)。短絡データの
  零相の励磁リアクタンス `xm` を読む
* **py:** 推移の計算の同期機に PSS (IEEE Std 421.5 の PSS1A 形。`openkeito.transition.PSS`、`add_machine_controls(pss=...)`)。
  有効電力が定格の 10 % に満たない機には付けず、警告に出す。`measure(end_time_s=...)`
* **py:** 計画値の 3 時刻以上を 1 本の推移の計算でつなぐ (`build_sequence`、`transition(times=[...])`、
  `run_transitions(chain=True)`、`measure(time=...)`、`TransitionRun.time_rows`、`switch_delay_s`、区間ごとの長さのリスト)
* **mcp:** `--root`・`--allow-any-path`・`--version`、`run_transitions` の `chain`・`times`
* 例 `examples/transition_three_times.json`

### Bug Fixes

* **model:** スキャンでダイオードをオフとみなす警告 (W192) を検証で出す
* **model:** 直列インピーダンスの条件 (E139) を、実行が使う段の係数の全部で確かめる
* **model:** 読み込みの誤り (E001) の hint と位置を、実際の値から作る
* **core:** 同じ時刻に開いて閉じたダイオードをイベントに残さない
* **py:** CGMES 3.0 の同期機の `r0`・`x0`・`r2`・`x2` を pu として読んでいた
* **py:** 推移の計算で、定格の無い発電機の定格を全部の時刻から決める。これまでは初めの時刻の出力から決めていて、
  出力が増える機が調速機の弁の上限に当たっていた
* **py:** 推移の計算で、負荷の有効電力だけを計画したときなどに、入り切りする部分がインダクタンスだけになり、実行が
  t = 0 の E200 で止まることがあった。そのような部分に 1 W を持たせる

### Performance Improvements

* **core:** 小さい回路の 1 刻みから、分割の確認と毎刻みの確保を除く (降圧チョッパで 215 → 168 ns/刻み)

### Refactoring・Documentation・Build

* **core:** 計時を `clock::Stopwatch` にまとめる (wasm で差し替えられる)
* **core:** テストの補助関数を `tests/common` にまとめる
* README を整え、モデル・Python・MCP の説明を `docs/model.md`・`docs/python.md`・`docs/mcp.md` に分けた。`CONTRIBUTING.md`、
  `SECURITY.md`、`CITATION.cff`、issue と PR のテンプレートを足した
* 文献の書誌を出版社の記録で確かめて直した
* `paper/`: 図表を再現するスクリプトと材料の整理。任意の extra `paper`
* crates.io・PyPI 向けのメタデータ (`rust-version` 1.85 を宣言)。CI で依存のライセンスを `cargo deny` で確かめる
* **ci:** ワークフローは手で始めたときだけ動く。マージの基準は手元の Windows の検査

## 0.5.0 (2026-11-22)

M4: 分布定数線路、非線形素子、制御ブロック、同期機、変換器の平均値モデル、刻みの中のスイッチング時刻、推移の計算、
線路での回路分割と並列化。モデル形式の版は `0.5` になった (0.1〜0.4 のモデルはそのまま読む)。

結果が変わるもの:

- `coupled_rl` (と、それに展開される部品) で零相と正相の比が大きいモデルの、t = 0+ の行 (比 1e6 で母線電圧が 1e-4
  ずれていた)。
- `bergeron_line` とスイッチ動作のあるモデルは新しい部品なので、該当する既存のモデルは無い。既存の例の `result.csv` と
  `events.csv` は、0.4.1 とバイト単位で同じ。
- これまで検証を通っていたモデルの一部が拒まれる: 理想素子のループ (E142)、電圧を支えるものの無いノード (E143)。
  どちらも、実行すれば E200 で止まっていたモデル。測定が選んだ端子・相の列が無いこと (E173) は `validate` で出る。
- `summary.json` の `solver` と `simulation` にキーが増えた (反復の回数、刻みの中の切り替えの回数、部分の数、スレッド数)。
- `openkeito-core` の `Element` (pub な trait) が変わった (下の BREAKING CHANGES)。モデルの形式、CLI、Python の API に
  破壊的な変更は無い。

### ⚠ BREAKING CHANGES

* **core:** `Element::prepare(&[f64])` は `prepare(&Stages)` に、`apply_gate` は `read_signals` になった。素子は `Send` で
  あること。素子が受け取る解と右辺は、自分の部分回路のスライスになった

### Features

* **model:** モデル形式 0.5。部品と制御ブロックを族ごとのモジュールに分け、部品を足すときに触る所を族のファイルと
  一覧の 1 行にした
* **core:** 段ごとの動作点の反復 (収束しなければ E205)、素子に渡す刻み幅と段の表、信号の出入りの口
* **core:** 分布定数線路 `bergeron_line`。損失は R/4・R/2・R/4 に集中、多相はモード変換 (平衡な線路は Clarke 変換、
  行列で与えた線路は L·C の固有ベクトル)。フェーザ解・定常初期化・周波数スキャンに対応。E230・E231、W230・W231
* **core:** 区分線形の `nonlinear_resistor` (表と、避雷器のべき乗の式)、`nonlinear_inductor`、`transformer` と
  `three_phase_transformer` の `saturation`。E260〜E264、W260・W261
* **core:** 制御ブロック 21 種 (伝達関数、積分器、1 次遅れ、進み遅れ、むだ時間、リミッタ、変化率リミッタ、不感帯、
  積・商・関数、選択、t = 0 の値の保持、時間関数、abc/dq0 変換、PLL、三相の測定)、状態を通る閉ループ、三相の部品と
  素子の信号の測定、制御電源 4 種。E240〜E244、E250・E251、W240
* **core:** `simulation.switching` = `interpolated`: 切り替え時刻で刻みを 2 つに分けて解く。既定は `grid` のまま。
  W270
* **core:** ダイオードと制御スイッチの抵抗が既定のまま、遮断中の電圧が 10 kV を超えると W271。抵抗の決め方を README と
  カタログに書いた
* **core:** 同期機 `synchronous_machine` (dq 軸のモデル 2.2 と 2.1、運動方程式、界磁電圧と機械トルクの信号、潮流からの
  初期化)。E280〜E282、W280
* **model:** 系統連系インバータの平均値モデル `grid_following_converter` (PLL、dq の電流制御、電流と電圧の制限) と、
  制御ブロック `dq_limiter`・`pi_dq`。E290、W290〜W293
* **core:** `bergeron_line` で回路を部分に分け、部分ごとの行列で解く。`simulation.partitioning` (`auto`・`every_line`・
  `off`) と `simulation.threads` (既定 1)。逐次と並列の結果はビット単位で同じ。E301、W301
* **model:** 理想素子のループ (E142) と、電圧を支えるものの無いノード (E143) を検証で見つける。スイッチや故障の時刻で
  後から起きる場合は W142・W143
* **cli:** `openkeito run --threads N`。`summary.json` に、動作点の反復・制御ループの反復・刻みの中の切り替えの回数、
  部分の数とスレッド数
* **py:** 変換器で、発電機を同期機に (`generators="machine"`)、sgen・蓄電池を変換器に (`inverter_model="converter"`)
  選べる
* **py:** PowSyBl の変換で、短絡データ (x″、零相、結線、接地) を、IIDM の拡張、CGMES の EQ の SC の属性、引数
  `short_circuit_data` から読む
* **py:** 計画値の変化を追う推移の計算 `openkeito.transition` と、`pandapower`・`powsybl` の `transition`・
  `run_transitions`
* **mcp:** 道具 `run_transitions`。CGMES のファイルの短絡の属性を MCP の道具でも読む

### Bug Fixes

* **core:** 零相と正相の比が大きい結合 RL で、履歴項の行列の積が桁を落とし、t = 0+ の電圧がずれていた
* **model:** 測定が選んだ端子・相の列が無いことを、`run` でなく `validate` で知らせる

### Performance

* **core:** `bergeron_line` の履歴の読み出しを刻みごとに 1 回にした。輪状の基準系統で `pi_line` の 0.87〜1.02 倍
* **core:** 族ごとのモジュール分けで遅くなった分を、小さな補助関数の `#[inline]` で戻した。分割しない回路の 1 段を、
  部分の手間なしで解く

### Documentation

* `docs/performance.md` の数字を、コアを固定して取り直した (速いコアと遅いコアが混在する機械で、以前の値は 8〜25 %
  長かった)。線路の分割と並列、M4 の部品、推移の計算の時間を足した
* `docs/numerical-method.md` に、M4 の部品と方法、比べて捨てた方式の表、文献を足した

## 0.4.1 (2026-11-22)

M0〜M3 のレビュー (issue #8〜#23) で見つかった不具合の修正。モデル形式の版は `0.4` のまま。

結果が変わるもの:

- `step` 波形を使うモデル。ステップの時刻の行は `before` の値になり、`events` に `step` が載る。
- `end_time_s / time_step_s` が丸めで整数をわずかに下回っていたモデル (60 s / 2.5 µs など) は、刻みが 1 つ増える。
- これまで検証を通っていたモデルの一部が拒まれる (E113、E123、E125、E139、E155、E194、ケース名の E402)。

### Bug Fixes

* **model:** 検証の抜けをふさいだ。`fault` の `phases: []` と `ground: true` で `validate` が panic していた。
  故障の相のノードの `gnd`・重複 (E123)、列名が重複するモデル (E125・E155・E194)、解けないほど離れた零相と正相
  (E139)、1e12 を超える刻みの数 (E113) を拒み、出力が 1e8 行を超えると警告する (W114)。刻みの数は整数から 1e-6
  以内なら丸める。`pi_line` だけが接地につながる系統を E140 にしていた。ケース名は、大文字と小文字だけの違い、
  末尾の点、Windows のデバイス名、バッチ自身のファイル名を拒む (E402)。バッチの inline モデルは JSON のまま持ち、
  モデルでもパスでもない値は E403。E001 の文面を文書の種類に合わせた
* **core:** `step` 波形の電源が、指定の時刻より 0.29 刻み (2S-DIRK)・0.5 刻み (台形則) 早く効いていた。スイッチと
  同じく、`time_s` 以後の最初の格子点の出力のあとで値を変える。結合 RL の行列が丸めで特異になると panic していた
  (E204)。電流零点を待ったまま終わったスイッチと故障を警告にする (W221)。失敗した実行でも、そこまでのイベントと
  回数を返す。格子点と時刻を比べる許容を、長い実行でも足りるようにした
* **cli:** `--force` は、実行の前に前の結果のファイルを消す。失敗した実行の summary にイベントとソルバの回数を
  書く。バッチの inline モデルの誤りは、そのケースの診断になる。Python の `run_batch` でもケース名を検査し
  (`out` の外に書けた)、既にあるバッチの結果は `force` なしでは拒む。`validate` がバッチファイルを見分け、
  ケースのモデルも検証する。run と scan、バッチの要約の書き出しの重複をまとめた
* **py:** pandapower のタップは、潮流が当てる場合 (`tap_changer_type` が Ratio・Symmetrical・Ideal で `tap_side`
  が hv・lv) だけ当てる (母線電圧が 4.8e-2 pu ずれていた)。片端が開いた枝、休止中の母線につながる線路を残す。
  `g_us_per_km` を入れる。開いた側がデルタの変圧器を、無負荷の電力で表す。`schedule_from_opf` (AC) が無効電力も
  計画値に入れる。計画した電力は潮流に入る値 (`scaling` で割る)。外乱の名前の重複、存在しない母線の故障、
  収束しない時刻、NaN の計画値を、分かるエラーにする。潮流の設定を `power_flow_options` で渡せる
* **mcp:** pickle ファイルを読まない。pandapower の JSON が、pandapower 自身の書かないモジュールの物体を名指し
  していたら拒む。既存のファイルは `force` なしでは上書きしない。使い方の誤りを、理由の付いた ToolError にする。
  `query_results` は `max_rows` 行・20 000 個の値・500 列までを返し、列の多いモデルの summary は列名だけを返す

### Documentation

* README・AGENTS・numerical-method に、上の動作と、モデル形式の版 (0.4)、M3 の状況を書いた

### Build・CI

* Python の lint (pyflakes) と、Python 3.10 のジョブを加えた

## 0.4.0 (2026-11-21)

Python・潮流からの初期化・計画値・MCP (計画の M3)。Python パッケージと一括実行、pandapower と PowSyBl (CGMES) の
潮流から始める変換、計画値ファイルと時間断面の並列実行、MCP サーバーを加えた。モデル形式の版を `0.4` に上げた
(`three_phase_load`・`three_phase_current_source`・`three_phase_ideal_transformer`)。`0.3` 以前のモデルはそのまま
読める。新しいファイル形式は一括実行 (`openkeito-batch` 0.1) と計画値 (`openkeito-schedule` 0.1)。

### Features

* **cli:** 実行をライブラリ (`openkeito_cli`) にし、`openkeito batch` (ケースの並列実行、`batch-summary.json`・
  `batch-metrics.csv`) と、summary の列ごとの統計 (`result.statistics`) を加えた。新しい診断は E400〜E402
* **py:** Python パッケージ `openkeito` (PyO3 の abi3 拡張 `openkeito._native` と純 Python の包み)。`run`・`scan`・
  `validate`・`schema`・`components`・`run_batch`、numpy の列、`OpenKeitoError` の診断
* **core:** 三相の負荷 (定インピーダンス) と三相の電流源を追加し、形式を 0.4 にした
* **model:** 計画値ファイルの形式と検証を追加。新しい診断は E500〜E507
* **cli:** `openkeito validate` が計画値ファイルを検証し、`openkeito schema --schedule` を加えた
* **py:** pandapower からの変換 (潮流解を定常値にする)、計画値 (`Schedule`)、OPF からの計画値
  (`schedule_from_opf`)、時間断面 (`run_time_slices`) を追加
* **core:** 三相の理想変圧器 (対称な移相器) `three_phase_ideal_transformer` を追加
* **py:** PowSyBl (CGMES) からの変換と、IIDM の計画値・時間断面を追加。既定の潮流は計画値を守り、最大の発電機を
  スラックにし、残る不つり合いを母線の発電機に持たせる
* **mcp:** MCP サーバー `openkeito-mcp` (9 つの道具) を追加

### Refactoring

* **py:** 変換器の共通部分 (対応表、潮流との比較、時間断面) を `openkeito.convert` に分けた

### Build・CI

* Python パッケージをビルドして pytest を走らせるジョブを 3 OS に加え、pandapower、pypowsybl と
  MCP SDK を入れた

## 0.3.0 (2026-11-21)

三相 (計画の M2)。三相の部品と故障、フェーザ解による定常初期化、周波数スキャン、疎行列の LU を加えた。
モデル形式の版を `0.3` に上げた。`0.1`・`0.2` のモデルはそのまま読める。古い版と書いて `0.3` で加えたもの
(三相の部品、`bus_voltage` の出力、`simulation.initialization`、`simulation.linear_solver`、`frequency_scan`)
を使うと E102 になり、ヒントに必要な版と各版の追加が出る。

### Features

* **core:** 三相の部品と故障を追加。三相電源 (内部インピーダンス付き)、結合 RL、π 形線路 (区間数)、単相変圧器、
  三相変圧器 (単相器 3 台のバンク。Yy0/6・Yd1/5/7/11・Dy1/5/7/11・Dd0/6)、故障 (相・地絡・故障抵抗・相ごとの電流零点での除去)。
  母線 `b` の相はノード `b.a`・`b.b`・`b.c`。新しい診断は E124、E133〜E138、E153、E154、E173。故障電流を対称座標法と、
  変圧器を等価回路と、π 形線路を分布定数の解と比べるテストを含む
* **core:** 定常初期化 (`simulation.initialization`: `"steady_state"`) と周波数スキャン (`frequency_scan`) を追加。
  密行列の LU を実数と複素数で共通にした。新しい診断は E180〜E182、W183、W184、E190〜W193、E203、W220
* **cli:** `openkeito scan` (`scan.csv`) と、定常初期化の summary (`initialization`) と `phasors.csv` を追加
* **core:** 疎行列の LU (faer。列の並べ替えは 1 回、分解の前に行の尺度合わせ) を加え、`simulation.linear_solver`
  (`auto`・`dense`・`sparse`) で選べるようにした。`auto` は未知数 16 以上で疎行列。M1・M1.5 の回路は密行列のまま
* **cli:** summary の `solver` に、使った線形ソルバと条件数の見積もりの最大を出す

### Bug Fixes

* **core:** t = 0+ の解で電源を ε (1e-6 刻み) の時刻に取る。電源に直接つながるコンデンサの電流が t = 0+ で 0 になり、
  台形則ではその誤った導関数が減衰せずに残っていた (M1 から)。M1・M1.5 の例で変わるのは最初の行だけ
* **core:** `scan.csv` の相互インピーダンスの列名を `Zmag(n;m)` にした。コンマで見出しの欄が余分に分かれていた

### Build・CI

* テストのビルドを opt-level 1 にした
* openkeito-core が wasm32-unknown-unknown でビルドできることを CI で確かめる

## 0.2.0 (2026-11-21)

パワエレの試作 (計画の M1.5)。ダイオード、制御信号で動くスイッチ、最小限の制御ブロックを加え、降圧チョッパと
単相ダイオード整流器を解析解と比べた。モデル形式の版を `0.2` に上げた。`0.1` のモデルはそのまま読める。`0.1` と書いて
`0.2` で加えたもの (diode、controlled_switch、controls、信号の出力、output_interval_steps) を使うと E102 になる。

### Features

* **core:** ダイオード・制御スイッチ・制御ブロックを追加。ダイオードと制御スイッチは導通時・遮断時の抵抗を持つ 2 値抵抗
  (既定 1 mΩ・1 MΩ)。状態が変わった格子点で全ダイオードの状態を確定し、決まらなければ E202 にする。制御ブロックは
  constant、gain、sum、triangle_wave、comparator、pi、measurement で、出力は次の刻みに効く。新しい診断は E102、E132、
  E170〜E172、E202。降圧チョッパ (連続・不連続導通、PI 制御) と単相ブリッジ整流器 (抵抗負荷・コンデンサ入力) を
  厳密解と教科書の式に比べるテストを含む
* **cli:** `events.csv` に全部のスイッチ動作を書き、`summary.json` に解き直しの回数と計算時間の内訳 (`timing`) を加えた。
  `summary.json` の `events` は先頭 100 件になり、`event_count` と部品ごとの件数が付く

## 0.1.0 (2026-11-20)

最初の版 (計画の M0・M1)。線形の R・L・C、電源、理想スイッチの回路を、JSON のモデルからコマンド 1 つで解く。
モデル形式の版は `0.1`。

### Features

* **model:** JSON のモデル形式と検証を追加。単位をフィールド名に入れ、未知のフィールドと指数文字のない数値 (`1.1141-6`) はエラーにして直し方を返す。部品の一覧と JSON Schema を出せる
* **core:** 節点解析と 2S-DIRK・台形則のソルバを追加。R・L・C、電圧源・電流源、理想スイッチ (時刻指定、電流零点での開放) に対応し、解析解と比べるテストを含む
* **cli:** `openkeito` コマンド (`validate`、`run`、`schema`、`components`) を追加。`run` は `result.csv` と `summary.json` を書く
