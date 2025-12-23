# 超軽量IDE（仮称: Ferrum / Oxide）設計仕様書（MVP）

## 0. 概要
本プロダクトは「超軽量」「誤動作しにくい（Rustの所有権/型/状態機械で不正状態を排除）」「機能最小（Explorer / Editor / Terminal）」を満たすIDEを提供する。  
利用形態は **AIによるバイブコーディング（差分適用）中心**とし、手入力による開発体験の最適化はMVPでは優先しない。

---

## 1. 目的
- プロジェクト（ディレクトリ）を開き、ファイルを探索できる（Explorer）
- 1ファイルを表示・編集・保存できる（Editor）
- ワークスペース直下でコマンド実行できる（Terminal）
- AIが出力する変更（diff / 構造化編集）を **安全に検証して適用**できる

---

## 2. 非目標（MVPでやらない）
- LSP統合（補完・診断・定義ジャンプ等）
- Git GUI / マージ支援
- プラグイン機構
- 高度なタブ/分割ビュー管理
- リッチなシンタックスハイライト（最小 or 無し）
- 設定項目の大量追加（基本はハードコードでよい）

---

## 3. 主要ユースケース

### UC-01: ワークスペースを開く
1. ルートディレクトリを選択
2. Explorerにファイル一覧を表示
3. ファイル選択でEditorに表示

### UC-02: AIパッチを適用する（最重要）
1. AIが `unified diff` または `構造化編集(JSON)` を出力
2. IDEが検証（対象ファイル存在、ベースバージョン一致、hunk一致など）
3. Preview（変更概要）を提示
4. 適用し、保存または未保存状態にする（MVPは即保存でも可）
5. 失敗時はロールバックし、理由を表示

### UC-03: ターミナルでビルド/実行する
1. ワークスペース直下でコマンドを起動（例: `cargo test`）
2. stdout/stderrをIDE内に表示
3. 実行中のキャンセルが可能

---

## 4. UI仕様（最小）

### 4.1 レイアウト
- 左: Explorer（ツリー or フラット）
- 中: Editor（MVPは1ファイルのみ表示でも可）
- 下: Terminal（折りたたみ可能）

### 4.2 主要操作
- `Ctrl+P` : ファイル検索（簡易）
- `Ctrl+S` : 保存
- `Ctrl+`(任意) : Terminal表示切替
- `Apply Patch` : AIパッチ適用
- `Patch Log` : 適用結果/失敗理由ログ

---

## 5. アーキテクチャ方針

### 5.1 分離
- `core`（純ロジック、UI非依存）
- `ui`（描画/入力）
- `app`（イベントループ、依存注入）

**依存方向**: `ui -> core` のみ（逆は禁止）

### 5.2 副作用の境界
- ファイルI/O、プロセス起動は `core` 内でも「境界モジュール」に隔離
- 状態更新は reducer 的にまとめ、テスト容易性を最大化

---

## 6. Rustで誤動作を潰す設計原則（最重要）

### 6.1 不正状態を型で表現できないようにする（状態機械）
ワークスペース未オープン時に編集/ターミナル操作が走る、などを型で禁止する。

例:
- `AppState::NoWorkspace`
- `AppState::WorkspaceOpen(WorkspaceState)`

`NoWorkspace` 状態では `OpenWorkspace` 以外のイベントを原理的に処理できない。

### 6.2 共有可変状態を極小化（単一所有＋メッセージ駆動）
- ドキュメント・ワークスペース状態は `WorkspaceState` が単一所有
- UIは `&mut Document` のような参照を保持しない
- UIは `Command/Event` を発行し、`core` が適用する

### 6.3 参照ではなくIDで結合する
- ファイルは `PathBuf` または `DocumentId` で指定
- Explorer → Editor は「ID/Pathの通知」だけで連携する

### 6.4 `Result` 徹底（エラーを握り潰さない）
- 保存、パッチ適用、プロセス起動などはすべて `Result`
- UIは必ずエラーメッセージ/ログに可視化する

### 6.5 編集はトランザクションで（検証→適用→確定 / ロールバック）
- パッチ適用は「事前検証」「プレビュー生成」「適用」「確定」の段階を持つ
- 失敗時は必ず元に戻せる（スナップショット or 操作ログ）

---

## 7. コアデータモデル

### 7.1 Workspace
- `root: PathBuf`
- `files_index: Vec<PathBuf>`（MVP: 起動時スキャン）
- `open_doc: Option<DocumentId>`

### 7.2 Document
- `id: DocumentId`
- `path: PathBuf`
- `text: Rope or String`（大きいファイルに備えるならRope）
- `dirty: bool`
- `rev: u64`（AIパッチのベース整合性検証用）

### 7.3 Patch / Transaction
- `Patch` : unified diff のAST（またはJSON編集コマンド）
- `EditTransaction` : `{ target_file, base_rev, ops, preview }`
- 適用関数: `apply(tx) -> Result<AppliedTx, PatchError>`

### 7.4 Terminal
- `TerminalSessionId`
- `status: Idle | Running{ child }`
- `stdout_buf / stderr_buf`（リングバッファ）

---

## 8. AIバイブコーディング機能仕様

### 8.1 対応入力（MVP）
以下どちらか（または両方）を採用する。

#### A) Unified Diff（推奨: AIとの相性が良い）
- AI出力をそのまま貼り付けて適用できる

#### B) 構造化編集JSON（推奨: 位置指定で安全）
例:
```json
{
  "file": "src/main.rs",
  "base_rev": 12,
  "edits": [
    { "range": [10,0,12,5], "text": "new text" }
  ]
}
```

### 8.2 安全性（誤適用防止）
- `base_rev` が一致しない場合は原則拒否（「再生成してください」）
- diffはコンテキスト一致の検証を強める（fuzzy適用を弱める）
- 適用前に Preview（変更行数、ファイル、影響範囲）を生成する

### 8.3 失敗時の挙動
- 状態は一切変更しない（ロールバック or そもそも適用しない）
- 失敗理由を `PatchError` として表示（どのhunkが不一致か等）

---

## 9. Explorer仕様（MVP）
- ルート配下のファイル/ディレクトリ一覧を表示
- クリックでファイルを開く
- 更新（再スキャン）ボタン（MVP）
- 除外（例: `target/`, `.git/`）は固定でよい

---

## 10. Editor仕様（MVP）
- 1ファイル表示（タブ無しでも可）
- 最低限のカーソル移動/入力/削除
- 保存
- `dirty` 表示
- AIパッチ適用による変更反映（主戦場）

---

## 11. Terminal仕様（MVP）
- ワークスペース直下でコマンド実行
- stdout/stderrを表示
- 実行中キャンセル（kill）
- 出力はリングバッファ（最新N行）でメモリを守る

---

## 12. パフォーマンス要件（超軽量）
- 起動時スキャンは最小限（必要なら遅延化）
- ドキュメントは開いたものだけ保持
- 出力ログ/ターミナルはリングバッファ
- 依存クレートは最小限

---

## 13. 推奨技術選定（候補）
- GUI:
  - `ratatui`（TUI最軽量・MVPに最適）
  - `egui/eframe`（実装速度・デバッグ容易）
  - `iced`（型安全UI思想、規模次第）
- テキスト:
  - `ropey`（大きいテキストに強い）
  - MVP最小なら `String` でも可（後で差し替え）

---

## 14. ディレクトリ構成（提案）
```
ide/
  crates/
    core/
      src/
        workspace.rs
        document.rs
        patch.rs
        terminal.rs
        event.rs
        state.rs
        reducer.rs
    ui/
      src/
        explorer_view.rs
        editor_view.rs
        terminal_view.rs
        app.rs
  Cargo.toml
```

---

## 15. MVPロードマップ

### Phase 0: 基本骨格
- Workspace open
- Explorer表示
- ファイル読み込み→Editor表示
- 保存

### Phase 1: Terminal
- 実行 + 出力 + キャンセル

### Phase 2: AIパッチ適用（最重要）
- diff/JSON解析
- 検証→プレビュー→適用→ロールバック
- ログ表示

### Phase 3: UX最低限
- `Ctrl+P` 検索
- 変更箇所の簡易表示
- エラーログビュー改善

---

## 16. テスト戦略（誤動作ゼロに近づける）
- `core` を重点テスト
  - patch適用の成功/失敗/ロールバック
  - `base_rev` 不一致
  - 保存失敗時の挙動
- 可能なら property test（編集操作の整合性）
- `panic` しない方針（unwrap禁止など）
