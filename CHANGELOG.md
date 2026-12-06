# Changelog

OpenKeito の変更履歴。Conventional Commits 1.0.0 のコミットをもとに書き、バージョンは SemVer 2.0.0 に従う。
バージョンの正は `Cargo.toml` の `[workspace.package]` の `version`。手順は `AGENTS.md` の「Versions and releases」を参照。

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

* **py:** 公開前の検査（`scripts/check_public_manifest.py`）で、著者の名前を書くと決めた行だけを許し、ほかの行の名前（手元のパスなど）は今までどおり止める（#74）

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

* **docs:** `docs/model.md` の Expression（演算子の優先順位の表、真偽の値、NaN と短絡しないこと、関数 20 個と定義域、値が飛ぶ式の切り替えの時刻、版による名前の予約）、形式 `0.10` の説明、E251・E243 の説明、`docs/numerical-method.md`（先読みの段落: 比較の式は `comparator` と同じ）、`README.md`（形式の版、例の表）、`crates/openkeito-wasm/README.md`（`acos`・`asin` は最後の桁が違いうる、`floor` などは同じ、比較の境目の注意、差の表）、`web/README.md`（`web/dist` 54 ファイル・4.64 MB、27 例）、schema に出る `expression` の `inputs`・`expression` の説明（`0.10` で予約される名前、演算子の一覧への手がかり）、`plan.md`（6.15 の決定と結果、8 章・9 章）（#69）
* **docs:** `docs/model.md`（Dependent sources の節、Loops、E142 の説明、形式 `0.10`、`simulation.switching` の既定、診断の表 E140–E145・W142–W144）、`docs/numerical-method.md`（Dependent sources の節: 書き込みの表、非対称な行列、検査、部分。文献に Vlach・Singhal を追加、Verification）、`README.md`（例の表）、`AGENTS.md`、`web/README.md`（記号の表、`web/dist` 53 ファイル・4.62 MB）、`crates/openkeito-wasm/README.md`（コマンドとの差）、`scripts/README.md`（図記号の照合表に 4 種を「規格に無い記号」として追加）、`docs/performance.md`、`plan.md`（6.13 の版の表、6.14 の決定と結果、8 章・9 章）

### Tests & Performance

* **core, model:** 閉じた式（4 種、ポートが gnd に付かない回路も）、反転増幅器の刻みによらない利得、1 刻み遅れの版の増え方、RC の充電の次数、精密整流の零点、定常と scan、部分の分け方、理想変圧器 2 通りとの比較、検査とソルバの一致（E142・E143 と W142・W143・E200）、利得による特異（E144）と利得によらない特異（E145: `vcvs` の出力と `cccs`・`ccvs` の測る口、利得 0・0.5・1・2・−3。電流源と制御の口にしかつながらない節点）の区別、測った電流が戻るループ（W144 で閉じた式と 1.9e-16（許容 1e-12）、β = 0・k = 0 は E144）、600 未知数を超える組（W144 と実行の E200）のテストを足した。修正を外すと落ちることを 13 か所で確かめた
* v0.15.0 の例 24 件の CSV 57 ファイルと `validate` の文書がバイト単位で同じ。例 11 件の計算時間は 0.15.0 と −1.0〜+0.5 %（`docs/performance.md`）
* **model, cli:** `expression` の比較・論理と 6 関数のテストを足した（#69）: 優先順位（20 組の、括弧を省いた式と C の規則で括弧を補った式の命令の列が同じ）、比較の連鎖の E243 と列、単独の `=`・`&`・`|`、真理値表（6 つの比較と 2 つの論理を −1・−0・0・0.5・1・NaN の 36 組で、`!` を 6 つで、ビット単位）、短絡しないこと、`acos`・`asin` の閉じた値と定義域の端（±1 は有限、1 + 2⁻⁵² は NaN）、`floor`・`ceil`・`trunc`・`round` の ±0・±0.5・±1.5・±2.5・0.49999999999999994・2⁵² − 0.5・2⁵³（ビット単位）、版による E102 と名前の予約、`acos` の E251 と止まる前の 12 行。例 `expression_logic.json` は、同じゲートを `sign`・`abs` で書いた式、`comparator` 2 つと `product` で組んだものと、`grid`・`interpolated` の両方で `result.csv`・`events.csv` がバイト単位で同じ。`interpolated` の切り替えの時刻は asin(a)/ω などの閉じた式と 1e-12 s 以内（[crates/openkeito-cli/tests/expression_logic.rs](crates/openkeito-cli/tests/expression_logic.rs)、[crates/openkeito-model/tests/expression_logic.rs](crates/openkeito-model/tests/expression_logic.rs)）。直しを外すと落ちることを 10 か所で確かめた
* v0.15.0 の例 24 件の CSV 57 ファイルと、#70 をマージした main（6e71850）の例 26 件の CSV 61 ファイルが、#69 のあとでも `validate` の文書とともにバイト単位で同じ。式を使う例 `expression_control.json`（100 万刻みに延ばし、1 つの P コアに固定して交互に 15 回の中央値を 3 組）の計算時間は 0.15.0 と −0.7〜+0.4 %（#69）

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
* **docs:** `docs/python.md`（Grid-connection tests、Response metrics、Requirement files）、`docs/model.md`（診断 E510〜E517 の行）、`README.md`・`AGENTS.md`・`paper/README.md`・`plan.md`（M11 段 2 の結果、段 1 の残り 3 つの決定）を更新。`docs/numerical-method.md`（刻みの中の頂点の preview、PWM インバータの 25 µs と PI 電流制御の数字）、`docs/performance.md`（頂点を見ても計算時間は変わらない）、`docs/model.md`（`thyristor` のゲートのパルス）、`paper/README.md`・`paper/figures/pwm_accuracy.py`（25 µs の数字）を直した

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
* **docs:** `docs/model.md`（形式 `0.9`、`thyristor`）、`docs/numerical-method.md`（サイリスタ、大きい刻みの三相 PWM インバータ）、`docs/performance.md`（PWM インバータの計算時間、8 台の系統）、`README.md`・`web/README.md`・`paper/README.md`・`scripts/README.md`（IEC 60617 照合表 59 種）・`AGENTS.md`・`plan.md`（M11 段 1 の結果と 9 章の未決）を更新

## 0.13.0 (2026-11-25)

M10 段 2〜4（AI 制御用 Python コールバック口、結果不変ホットパス整理、ONNX 設計・OpenEMT 比較計画・RMS 設計整理、および M8 残課題・論文連携図表の整備）: `openkeito.run` から Python の制御関数を毎ステップ／指定の制御周期で呼べる外部制御インターフェースと診断 `E252` を追加し、既存結果を変えないホットパス整理と制御負荷計測、`paper/` の検証図表、Firefox 動作確認および IEC 60617 チェックリスト 58 種更新をまとめた。モデル形式の版は `0.8` のまま、`0.1`〜`0.8` の既存モデルはそのまま読め、v0.12.0 の例 23 件の実行結果 CSV（55 ファイル）は 0.12.0 とバイト単位で同じ。

### Features

* **py, cli, core:** Python コールバック制御口を追加: `Simulator::run_with_controller` / `run_with_stats_and_controller`、`Controls::evaluate_with_overrides` / `evaluate_preview_state`、`openkeito_cli::run_loaded_with_controller`、`openkeito.run(..., controller=..., control_period_s=..., control_interval_steps=...)` を追加し、`t = 0` および指定の制御更新周期で最新計測値・出力値・信号値を渡して返却された信号上書きをゼロ次ホールドで保持しつつ同一格子点の後段ブロックおよび `interpolated` の `preview` に反映する。不正引数・コールバック例外・未知信号・非有限値の安全停止（途中行保持・診断 `E252`）を実装し、`controller` 未使用時の通常経路への影響をゼロに抑えた（[python/tests/test_ai_control.py](python/tests/test_ai_control.py)）
* **core:** ゼロオーバーヘッド制御計算時間計測口（`Timing::control_s`、`Simulator::with_detail_timing`、`OPENKEITO_DETAIL_TIMING=1`）とクリーンルーム 5 部分基準ケース（`control_breakdown_and_threads`）を追加（C12 数値振動係数単体試験も `analytic.rs` に追加）

### Performance

* **core:** 既存出力のビット一致を保ったまま、`PartRun::stage` の毎段 `moved` 動的配列確保の廃止（`bool` 追跡＋`#[cold]` 失敗収集分離）、`SynchronousMachine` 3 相 `(sin, cos)` 一括キャッシュ・`reduced(stage.alpha)` 共有、`Sum` / `Product` の 4 入力以内インライン配列保持を適用（[docs/performance.md](docs/performance.md)）

### Documentation, Web & Paper

* **paper:** `paper/figures/ieee39_diagram.py`、`paper/figures/expression_control.py`、`paper/figures/ai_control.py` を `paper/make.py` と [python/tests/test_paper_figures.py](python/tests/test_paper_figures.py) に追加
* **docs, web, scripts:** `docs/{model,performance,python}.md`、`web/README.md`（Firefox 動作確認記録）、`scripts/README.md`（IEC 60617 チェックリスト 58 種更新）、`plan.md`（3 章改定・RMS 設計メモ・OpenEMT 比較計画・ONNX クレート評価設計メモ・段 2〜4 結果）を更新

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

* 公開マニフェスト（`scripts/public_manifest.json`・`scripts/check_public_manifest.py`、公開切り出し時の `public_redactions` 除外ルールと `--strict` / `--export-dir` 対応）、Rust 外部クレート 133 件の `THIRD-PARTY-LICENSES` 生成・検証（`scripts/generate_licenses.py`）、CI（`.github/workflows/ci.yml`）の `--remap-path-prefix` と厳格マニフェスト検証、技術宿題メモ（`scripts/README.md`）を追加
* 公開向け整理として `docs/performance.md` から外部解析ソフトとの比較節を削除し、`docs/numerical-method.md`・`crates/openkeito-core/tests/steady_state.rs` の 2S-DIRK 誤差記述から固有製品名・ローカル比較表現を削除、`README.md`・`web/README.md`・`docs/model.md`・`docs/python.md`・`AGENTS.md`・`plan.md`・`CITATION.cff` を更新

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

* `docs/model.md`（形式 `0.6`、`E001` 一括返却・`json_path`・重複キー、`E700`）、`docs/python.md`（YNyn6、再並列・タップ切替）、`docs/numerical-method.md`、`README.md`、`plan.md`、`CITATION.cff` を更新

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
  付けて起動する (740e221)
* **cli:** 不正なモデルの文書の `errors` から警告が外れ、`warnings` に入る (4a0c1c5)
* **cli:** ライブラリのコマンドと `batch` は feature `native` (既定で有効) に移った。`default-features = false` で使うと
  無くなる (851d84e)

### Features

* **wasm:** クレート `openkeito-wasm` (wasm32-unknown-unknown、単一スレッド。`validate`・`run`・`scan`・`schema`・
  `components` を JSON の文字列で受けて返す。一括実行のファイルは E600) と、Node でネイティブと比べるテスト (b5bef61)
* **web:** ブラウザでソルバを動かすページ `web/` (例の実行と波形、モデルの編集と診断、周波数スキャン。Cloudflare Pages の
  手順つき) (c3a797c)
* **cli:** ファイルを使わない実行 `run_texts`・`scan_texts` (851d84e)
* **py:** PowSyBl の変換で、変圧器の時計数をモデルで回せる (`phase_angle_clocks="rotate"`。既定は `ignore`)。短絡データの
  零相の励磁リアクタンス `xm` を読む (f4ed264、b3f02a9)
* **py:** 推移の計算の同期機に PSS (IEEE Std 421.5 の PSS1A 形。`openkeito.transition.PSS`、`add_machine_controls(pss=...)`)。
  有効電力が定格の 10 % に満たない機には付けず、警告に出す。`measure(end_time_s=...)` (a5b8667)
* **py:** 計画値の 3 時刻以上を 1 本の推移の計算でつなぐ (`build_sequence`、`transition(times=[...])`、
  `run_transitions(chain=True)`、`measure(time=...)`、`TransitionRun.time_rows`、`switch_delay_s`、区間ごとの長さのリスト)
  (ce766b9)
* **mcp:** `--root`・`--allow-any-path`・`--version`、`run_transitions` の `chain`・`times` (740e221、d900dd0)
* 例 `examples/transition_three_times.json` (78afdbd)

### Bug Fixes

* **model:** スキャンでダイオードをオフとみなす警告 (W192) を検証で出す (1d5843b)
* **model:** 直列インピーダンスの条件 (E139) を、実行が使う段の係数の全部で確かめる (3fb50f0)
* **model:** 読み込みの誤り (E001) の hint と位置を、実際の値から作る (8d4fef1)
* **core:** 同じ時刻に開いて閉じたダイオードをイベントに残さない (4130b1f)
* **py:** CGMES 3.0 の同期機の `r0`・`x0`・`r2`・`x2` を pu として読んでいた (b3f02a9)
* **py:** 推移の計算で、定格の無い発電機の定格を全部の時刻から決める。これまでは初めの時刻の出力から決めていて、
  出力が増える機が調速機の弁の上限に当たっていた (b1d1cac)
* **py:** 推移の計算で、負荷の有効電力だけを計画したときなどに、入り切りする部分がインダクタンスだけになり、実行が
  t = 0 の E200 で止まることがあった。そのような部分に 1 W を持たせる (38e71d9)

### Performance Improvements

* **core:** 小さい回路の 1 刻みから、分割の確認と毎刻みの確保を除く (降圧チョッパで 215 → 168 ns/刻み) (174b758)

### Refactoring・Documentation・Build

* **core:** 計時を `clock::Stopwatch` にまとめる (wasm で差し替えられる) (3a2fa28)
* **core:** テストの補助関数を `tests/common` にまとめる (d4b0343)
* README を整え、モデル・Python・MCP の説明を `docs/model.md`・`docs/python.md`・`docs/mcp.md` に分けた。`CONTRIBUTING.md`、
  `SECURITY.md`、`CITATION.cff`、issue と PR のテンプレートを足した (dbc2439、fd99144)
* 文献の書誌を出版社の記録で確かめて直した (23260ad)
* `paper/`: 図表を再現するスクリプトと材料の整理。任意の extra `paper` (84428b7、0a3838b)
* crates.io・PyPI 向けのメタデータ (`rust-version` 1.85 を宣言)。CI で依存のライセンスを `cargo deny` で確かめる
  (f360221、df667af)
* **ci:** ワークフローは手で始めたときだけ動く。マージの基準は手元の Windows の検査 (4ce107a)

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
  あること。素子が受け取る解と右辺は、自分の部分回路のスライスになった (3d159e1、c5846df)

### Features

* **model:** モデル形式 0.5。部品と制御ブロックを族ごとのモジュールに分け、部品を足すときに触る所を族のファイルと
  一覧の 1 行にした (13f32af、7f143fb、6c38637)
* **core:** 段ごとの動作点の反復 (収束しなければ E205)、素子に渡す刻み幅と段の表、信号の出入りの口 (3d159e1)
* **core:** 分布定数線路 `bergeron_line`。損失は R/4・R/2・R/4 に集中、多相はモード変換 (平衡な線路は Clarke 変換、
  行列で与えた線路は L·C の固有ベクトル)。フェーザ解・定常初期化・周波数スキャンに対応。E230・E231、W230・W231
  (15c4527、84d26c8)
* **core:** 区分線形の `nonlinear_resistor` (表と、避雷器のべき乗の式)、`nonlinear_inductor`、`transformer` と
  `three_phase_transformer` の `saturation`。E260〜E264、W260・W261 (294c510)
* **core:** 制御ブロック 21 種 (伝達関数、積分器、1 次遅れ、進み遅れ、むだ時間、リミッタ、変化率リミッタ、不感帯、
  積・商・関数、選択、t = 0 の値の保持、時間関数、abc/dq0 変換、PLL、三相の測定)、状態を通る閉ループ、三相の部品と
  素子の信号の測定、制御電源 4 種。E240〜E244、E250・E251、W240 (d8a9561)
* **core:** `simulation.switching` = `interpolated`: 切り替え時刻で刻みを 2 つに分けて解く。既定は `grid` のまま。
  W270 (33727c6、7ff5478)
* **core:** ダイオードと制御スイッチの抵抗が既定のまま、遮断中の電圧が 10 kV を超えると W271。抵抗の決め方を README と
  カタログに書いた (12cfef5、66c3dfb)
* **core:** 同期機 `synchronous_machine` (dq 軸のモデル 2.2 と 2.1、運動方程式、界磁電圧と機械トルクの信号、潮流からの
  初期化)。E280〜E282、W280 (23981ff、a37a529、a3a0b40)
* **model:** 系統連系インバータの平均値モデル `grid_following_converter` (PLL、dq の電流制御、電流と電圧の制限) と、
  制御ブロック `dq_limiter`・`pi_dq`。E290、W290〜W293 (ecf924f、88a017d)
* **core:** `bergeron_line` で回路を部分に分け、部分ごとの行列で解く。`simulation.partitioning` (`auto`・`every_line`・
  `off`) と `simulation.threads` (既定 1)。逐次と並列の結果はビット単位で同じ。E301、W301 (b816cde、c5846df、2f24cf6)
* **model:** 理想素子のループ (E142) と、電圧を支えるものの無いノード (E143) を検証で見つける。スイッチや故障の時刻で
  後から起きる場合は W142・W143 (6a41180)
* **cli:** `openkeito run --threads N`。`summary.json` に、動作点の反復・制御ループの反復・刻みの中の切り替えの回数、
  部分の数とスレッド数 (67b45ed、a25f59a、b330868、2f24cf6)
* **py:** 変換器で、発電機を同期機に (`generators="machine"`)、sgen・蓄電池を変換器に (`inverter_model="converter"`)
  選べる (889a47c、3f793cd)
* **py:** PowSyBl の変換で、短絡データ (x″、零相、結線、接地) を、IIDM の拡張、CGMES の EQ の SC の属性、引数
  `short_circuit_data` から読む (68ca01b)
* **py:** 計画値の変化を追う推移の計算 `openkeito.transition` と、`pandapower`・`powsybl` の `transition`・
  `run_transitions` (404b5de)
* **mcp:** 道具 `run_transitions`。CGMES のファイルの短絡の属性を MCP の道具でも読む (46564c9、a785234)

### Bug Fixes

* **core:** 零相と正相の比が大きい結合 RL で、履歴項の行列の積が桁を落とし、t = 0+ の電圧がずれていた (45977b8)
* **model:** 測定が選んだ端子・相の列が無いことを、`run` でなく `validate` で知らせる (f93c521)

### Performance

* **core:** `bergeron_line` の履歴の読み出しを刻みごとに 1 回にした。輪状の基準系統で `pi_line` の 0.87〜1.02 倍
  (5425711)
* **core:** 族ごとのモジュール分けで遅くなった分を、小さな補助関数の `#[inline]` で戻した。分割しない回路の 1 段を、
  部分の手間なしで解く (1e17f39、1e70a91)

### Documentation

* `docs/performance.md` の数字を、コアを固定して取り直した (速いコアと遅いコアが混在する機械で、以前の値は 8〜25 %
  長かった)。線路の分割と並列、M4 の部品、推移の計算の時間を足した
* `docs/numerical-method.md` に、M4 の部品と方法、比べて捨てた方式の表、文献を足した
* plan.md に M4 の設計・結果・決定事項を書き、M4 を済、M5 を次にした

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
  モデルでもパスでもない値は E403。E001 の文面を文書の種類に合わせた (48a4dc4)
* **core:** `step` 波形の電源が、指定の時刻より 0.29 刻み (2S-DIRK)・0.5 刻み (台形則) 早く効いていた。スイッチと
  同じく、`time_s` 以後の最初の格子点の出力のあとで値を変える。結合 RL の行列が丸めで特異になると panic していた
  (E204)。電流零点を待ったまま終わったスイッチと故障を警告にする (W221)。失敗した実行でも、そこまでのイベントと
  回数を返す。格子点と時刻を比べる許容を、長い実行でも足りるようにした (fee03cd)
* **cli:** `--force` は、実行の前に前の結果のファイルを消す。失敗した実行の summary にイベントとソルバの回数を
  書く。バッチの inline モデルの誤りは、そのケースの診断になる。Python の `run_batch` でもケース名を検査し
  (`out` の外に書けた)、既にあるバッチの結果は `force` なしでは拒む。`validate` がバッチファイルを見分け、
  ケースのモデルも検証する。run と scan、バッチの要約の書き出しの重複をまとめた (89179b0)
* **py:** pandapower のタップは、潮流が当てる場合 (`tap_changer_type` が Ratio・Symmetrical・Ideal で `tap_side`
  が hv・lv) だけ当てる (母線電圧が 4.8e-2 pu ずれていた)。片端が開いた枝、休止中の母線につながる線路を残す。
  `g_us_per_km` を入れる。開いた側がデルタの変圧器を、無負荷の電力で表す。`schedule_from_opf` (AC) が無効電力も
  計画値に入れる。計画した電力は潮流に入る値 (`scaling` で割る)。外乱の名前の重複、存在しない母線の故障、
  収束しない時刻、NaN の計画値を、分かるエラーにする。潮流の設定を `power_flow_options` で渡せる (1431a0d)
* **mcp:** pickle ファイルを読まない。pandapower の JSON が、pandapower 自身の書かないモジュールの物体を名指し
  していたら拒む。既存のファイルは `force` なしでは上書きしない。使い方の誤りを、理由の付いた ToolError にする。
  `query_results` は `max_rows` 行・20 000 個の値・500 列までを返し、列の多いモデルの summary は列名だけを返す
  (1f6041d)

### Documentation

* README・AGENTS・numerical-method・plan に、上の動作と、モデル形式の版 (0.4)、M3 の状況を書いた (357eeca)

### Build・CI

* Python の lint (pyflakes) と、Python 3.10 のジョブを加えた (2ba09bd)

## 0.4.0 (2026-11-21)

Python・潮流からの初期化・計画値・MCP (計画の M3)。Python パッケージと一括実行、pandapower と PowSyBl (CGMES) の
潮流から始める変換、計画値ファイルと時間断面の並列実行、MCP サーバーを加えた。モデル形式の版を `0.4` に上げた
(`three_phase_load`・`three_phase_current_source`・`three_phase_ideal_transformer`)。`0.3` 以前のモデルはそのまま
読める。新しいファイル形式は一括実行 (`openkeito-batch` 0.1) と計画値 (`openkeito-schedule` 0.1)。

### Features

* **cli:** 実行をライブラリ (`openkeito_cli`) にし、`openkeito batch` (ケースの並列実行、`batch-summary.json`・
  `batch-metrics.csv`) と、summary の列ごとの統計 (`result.statistics`) を加えた。新しい診断は E400〜E402 (46c1a33)
* **py:** Python パッケージ `openkeito` (PyO3 の abi3 拡張 `openkeito._native` と純 Python の包み)。`run`・`scan`・
  `validate`・`schema`・`components`・`run_batch`、numpy の列、`OpenKeitoError` の診断 (59777bb)
* **core:** 三相の負荷 (定インピーダンス) と三相の電流源を追加し、形式を 0.4 にした (cbf46f7)
* **model:** 計画値ファイルの形式と検証を追加。新しい診断は E500〜E507 (76e0556)
* **cli:** `openkeito validate` が計画値ファイルを検証し、`openkeito schema --schedule` を加えた (565269a)
* **py:** pandapower からの変換 (潮流解を定常値にする)、計画値 (`Schedule`)、OPF からの計画値
  (`schedule_from_opf`)、時間断面 (`run_time_slices`) を追加 (754e631)
* **core:** 三相の理想変圧器 (対称な移相器) `three_phase_ideal_transformer` を追加 (451b136)
* **py:** PowSyBl (CGMES) からの変換と、IIDM の計画値・時間断面を追加。既定の潮流は計画値を守り、最大の発電機を
  スラックにし、残る不つり合いを母線の発電機に持たせる (68cb473)
* **mcp:** MCP サーバー `openkeito-mcp` (9 つの道具) を追加 (102f5fa)

### Refactoring

* **py:** 変換器の共通部分 (対応表、潮流との比較、時間断面) を `openkeito.convert` に分けた (463660c)

### Build・CI

* Python パッケージをビルドして pytest を走らせるジョブを 3 OS に加え (e7ac0d0)、pandapower (e23bd27)、pypowsybl と
  MCP SDK (0e2c7b8) を入れた

## 0.3.0 (2026-11-21)

三相 (計画の M2)。三相の部品と故障、フェーザ解による定常初期化、周波数スキャン、疎行列の LU を加えた。
モデル形式の版を `0.3` に上げた。`0.1`・`0.2` のモデルはそのまま読める。古い版と書いて `0.3` で加えたもの
(三相の部品、`bus_voltage` の出力、`simulation.initialization`、`simulation.linear_solver`、`frequency_scan`)
を使うと E102 になり、ヒントに必要な版と各版の追加が出る。

### Features

* **core:** 三相の部品と故障を追加。三相電源 (内部インピーダンス付き)、結合 RL、π 形線路 (区間数)、単相変圧器、
  三相変圧器 (単相器 3 台のバンク。Yy0/6・Yd1/5/7/11・Dy1/5/7/11・Dd0/6)、故障 (相・地絡・故障抵抗・相ごとの電流零点での除去)。
  母線 `b` の相はノード `b.a`・`b.b`・`b.c`。新しい診断は E124、E133〜E138、E153、E154、E173。故障電流を対称座標法と、
  変圧器を等価回路と、π 形線路を分布定数の解と比べるテストを含む (f593aa0)
* **core:** 定常初期化 (`simulation.initialization`: `"steady_state"`) と周波数スキャン (`frequency_scan`) を追加。
  密行列の LU を実数と複素数で共通にした。新しい診断は E180〜E182、W183、W184、E190〜W193、E203、W220 (5f09b9d)
* **cli:** `openkeito scan` (`scan.csv`) と、定常初期化の summary (`initialization`) と `phasors.csv` を追加 (0ef50c6)
* **core:** 疎行列の LU (faer。列の並べ替えは 1 回、分解の前に行の尺度合わせ) を加え、`simulation.linear_solver`
  (`auto`・`dense`・`sparse`) で選べるようにした。`auto` は未知数 16 以上で疎行列。M1・M1.5 の回路は密行列のまま (2621bcd)
* **cli:** summary の `solver` に、使った線形ソルバと条件数の見積もりの最大を出す (e61819e)

### Bug Fixes

* **core:** t = 0+ の解で電源を ε (1e-6 刻み) の時刻に取る。電源に直接つながるコンデンサの電流が t = 0+ で 0 になり、
  台形則ではその誤った導関数が減衰せずに残っていた (M1 から)。M1・M1.5 の例で変わるのは最初の行だけ (bc0b828)
* **core:** `scan.csv` の相互インピーダンスの列名を `Zmag(n;m)` にした。コンマで見出しの欄が余分に分かれていた (ab4d8f5)

### Build・CI

* テストのビルドを opt-level 1 にした (f652f49)
* openkeito-core が wasm32-unknown-unknown でビルドできることを CI で確かめる (dea6f03)

## 0.2.0 (2026-11-21)

パワエレの試作 (計画の M1.5)。ダイオード、制御信号で動くスイッチ、最小限の制御ブロックを加え、降圧チョッパと
単相ダイオード整流器を解析解と比べた。モデル形式の版を `0.2` に上げた。`0.1` のモデルはそのまま読める。`0.1` と書いて
`0.2` で加えたもの (diode、controlled_switch、controls、信号の出力、output_interval_steps) を使うと E102 になる。

### Features

* **core:** ダイオード・制御スイッチ・制御ブロックを追加。ダイオードと制御スイッチは導通時・遮断時の抵抗を持つ 2 値抵抗
  (既定 1 mΩ・1 MΩ)。状態が変わった格子点で全ダイオードの状態を確定し、決まらなければ E202 にする。制御ブロックは
  constant、gain、sum、triangle_wave、comparator、pi、measurement で、出力は次の刻みに効く。新しい診断は E102、E132、
  E170〜E172、E202。降圧チョッパ (連続・不連続導通、PI 制御) と単相ブリッジ整流器 (抵抗負荷・コンデンサ入力) を
  厳密解と教科書の式に比べるテストを含む (18aa6ab)
* **cli:** `events.csv` に全部のスイッチ動作を書き、`summary.json` に解き直しの回数と計算時間の内訳 (`timing`) を加えた。
  `summary.json` の `events` は先頭 100 件になり、`event_count` と部品ごとの件数が付く (3dd5fa5)

## 0.1.0 (2026-11-20)

最初の版 (計画の M0・M1)。線形の R・L・C、電源、理想スイッチの回路を、JSON のモデルからコマンド 1 つで解く。
モデル形式の版は `0.1`。

### Features

* **model:** JSON のモデル形式と検証を追加。単位をフィールド名に入れ、未知のフィールドと指数文字のない数値 (`1.1141-6`) はエラーにして直し方を返す。部品の一覧と JSON Schema を出せる (a8c0e14)
* **core:** 節点解析と 2S-DIRK・台形則のソルバを追加。R・L・C、電圧源・電流源、理想スイッチ (時刻指定、電流零点での開放) に対応し、解析解と比べるテストを含む (9338003)
* **cli:** `openkeito` コマンド (`validate`、`run`、`schema`、`components`) を追加。`run` は `result.csv` と `summary.json` を書く (9eac891)
