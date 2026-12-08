# Report HTML 共用報告頁面

把一份 JSON 報告資料轉成單檔離線 HTML, 供本儲存庫的掃描與檢查工具共用, Rust 函式庫與 CLI 使用同一份產生器

頁面含基本資訊, 統計卡片, 筆數分布條, 分頁表格, 關鍵字搜尋與程式碼上色, 跟隨系統深淺色, 樣式與指令稿都內嵌在檔案內, 開啟時無需網路
使用 Rust 1.89 以上的 stable 版本建置, 相依套件為 `serde_json` 與 `sha2`

```sh
cargo build --locked --release --manifest-path tools/report-html/Cargo.toml
report-html render --input report-data.json --out /path/to/report.html
cat report-data.json | report-html render --input - > report.html
report-html render --input report-data.json --style-dir /path/to/appearance-package
report-html render --input report-data.json --format md --out /path/to/report.md
report-html meta --tool code-health --tool-version 1.2.0 --format code-health-report/v1 --target /path/to/project --input rules.json
report-html meta --tool component-test --format component-test-report/v1 --runtime "Node v24.22.3" --at 2026-11-26T09:00:00Z
report-html meta --rows meta.json
```

`--format md` 改輸出 Markdown (預設 `html`), `--input -` 從標準輸入讀取, 省略 `--out` 時頁面印到標準輸出, `--out` 指定的檔案已存在時回報錯誤並保留原檔, 參數或資料錯誤以狀態碼 2 結束

## 報告資料

```json
{
  "schema": "report-html/v1",
  "title": "Code health 報告",
  "tags": [{ "label": "涵蓋範圍完整", "tone": "success" }],
  "info": [["掃描根目錄", "/path/to/project"], ["掃描檔案數", 42]],
  "note": "以下都是靜態分析的候選",
  "stats": [{ "label": "未使用", "value": 6, "tone": "warning", "bar": true, "section": 0 }],
  "sections": [
    {
      "label": "未使用",
      "empty": "沒有候選",
      "columns": [
        { "key": "path", "label": "檔案", "kind": "code" },
        { "key": "line", "label": "行", "kind": "number" },
        { "key": "evidence", "label": "證據" },
        { "key": "snippet", "label": "片段", "kind": "source", "lang": "ts" }
      ],
      "rows": [{ "path": "src/a.ts", "line": 4, "evidence": "No importing consumer in scope", "snippet": "export const unused = 1;" }]
    }
  ]
}
```

| 欄位 | 必要 | 內容 |
| --- | --- | --- |
| `schema` | 是 | 固定為 `report-html/v1` |
| `title` | 是 | 頁面標題 |
| `lang` | | 頁面語言, 預設 `zh-Hant-TW` |
| `tags` | | 基本資訊上方的標籤, `tone` 可用 `neutral`, `category`, `success`, `warning`, `error` |
| `meta` | | 共同欄位, 依固定順序排在基本資訊最前面, 見 [共同欄位](#共同欄位) |
| `info` | | 工具專屬的 `[名稱, 值]` 列表, 接在共同欄位之後, 樣式來源會自動附在最後一列 |
| `note` | | 統計卡片上方的說明文字 |
| `stats` | | 統計卡片, `value` 可為數字或文字, `bar` 為 `true` 且 `value` 是正整數時計入分布條, `section` 填分頁位置 (從 0 起算) 時標籤改為錨點 Tag, 點選後切到該分頁 |
| `panels` | | 獨立卡片, 依序放在統計卡片與分頁之間, 每個項目的寫法與 `sections` 相同, `label` 是卡片標題, `fold` 為 `open` 或 `closed` 時卡片可折疊 (預設展開或收合), Markdown 以 `<details>` 包住內容 |
| `sections` | | 每個項目是一個分頁, `kind` 決定內容, 預設 `table`, 各類型見下表, `empty` 是沒有資料時的文字, `note` 顯示在內容上方, `tags` 是內容上方的標籤, `count` 覆寫分頁上的數字 |
| `headings` | | 覆寫固定文字: `info`, `stats`, `sections`, `search`, `placeholder`, `style`, `distribution` |

| 區塊 `kind` | 欄位 | 呈現 |
| --- | --- | --- |
| `gallery` | `items: [{"src":"evidence/detail.png","alt":"入口細節"}]` | 以報告所在目錄為基準載入 PNG、JPEG、WebP 或 GIF, HTML 顯示圖與說明, Markdown 輸出圖片連結 |
| `table` | `columns` (`key`, `label`, `kind` 為 `text`/`number`/`code`/`source`, `lang`), `rows`, `filters: [{ key, label }]` | 可搜尋的條紋表格, 欄位太多時表格橫向捲動, 文字在詞的邊界換行, 每格至少 5em 寬, 超過 48 個顯示寬度 (中日韓文字算 2) 的句子至少 14em 寬, 長文字可展開閱讀全文, `filters` 依該欄的不重複值產生下拉篩選並與搜尋同時作用, 分頁數字為列數 |
| `cards` | `items: [{ value, label, note, tone, title }]` | 卡片格, `title` 是滑鼠提示, 分頁數字為卡片數 |
| `flow` | `columns` (欄名), `nodes: [{ id, column, label, detail, tone }]`, `edges: [{ from, to }]` | 由左到右的流程圖, 滑鼠移入或以 Tab 聚焦節點時顯示 `detail`, 指向不存在節點的連線略過, Markdown 輸出為 Mermaid 流程圖, `tone` 成為節點外框顏色 |
| `matrix` | `corner`、`columns`、`rows: [{ label, cells: [{ value, tone, label, detail } 或 null] }]`、`hint` | 計數矩陣, 點選格子在下方顯示 `detail`, `hint` 是尚未點選時的提示, 分頁數字為列數 |
| `list` | `items` (文字) | 項目清單 |
| `text` | `text` | 保留換行的段落, 分頁不顯示數字 |

### 共同欄位

每份報告用相同的欄位與順序描述來源, `meta` 有提供時, 未填的欄位顯示為 "未提供", `render` 指令會在標準錯誤列出這些欄位

| 欄位 | 顯示名稱 | 內容 |
| --- | --- | --- |
| `tool` | 工具 | 工具名稱與版本 |
| `format` | 報告格式 | 報告資料格式, 例如 `code-health-report/v1` |
| `target` | 檢查對象 | 檢查的資料夾或檔案, 以及範圍 |
| `revision` | 來源修訂 | Git commit 與該路徑下未提交的檔案數 |
| `generated` | 產生時間 | 24 小時制並附 UTC 位移, 例如 `2026-11-26 17:00:00 UTC+08:00` |
| `environment` | 執行環境 | 作業系統, 架構與執行環境版本 |
| `inputs` | 輸入檔案 | 每個輸入檔一列, 檔名與 SHA-256 前 12 碼 |

值可以是文字, 數字或文字列表 (每項一行), 能由工具取得的欄位以機械方式帶入: Rust 工具呼叫 `meta::collect`, 其他工具執行 `report-html meta`, 兩者輸出 `{"meta": {...}, "missing": [...]}`, `missing` 是收集不到的欄位
`--at` 把工具記錄的執行時間 (RFC 3339) 轉成產生時間的格式, 省略時使用目前時間, `--rows FILE|-` 讀取 meta 物件或含 `meta` 的報告資料, 依顯示順序輸出 `[顯示名稱, 值]`, 給不經過 report-html 產生 Markdown 的工具使用, 讓欄位, 時間格式與環境名稱只由 report-html 定義
工具或 AI 只補 `missing` 列出的欄位, AI 補上的值寫成 `{"value": "...", "by": "ai"}`, 頁面在值後面加上 "(AI 補充)", 其他欄位名稱與未標記的物件會回報錯誤

版本名稱採 `<名稱>/v<主版號>`: 讀取端必須跟著修改的變更才升主版號, 只新增選填欄位時維持 `v1`

資料內的所有文字都會跳脫後再放進頁面

### 程式碼上色

`code` 欄位顯示單行的路徑或名稱, `source` 欄位顯示保留換行的程式碼, 並依欄位的 `lang` 上色, 省略 `lang` 時不上色

| `lang` | 別名 | 上色範圍 |
| --- | --- | --- |
| `typescript` | `ts`、`tsx`、`javascript`、`js`、`jsx`、`mjs`、`cjs` | `//` 與 `/* */` 註解, 單雙引號與反引號字串, 關鍵字, `true` / `false` / `null` / `undefined`, 數值 |
| `rust` | `rs` | 可巢狀的區塊註解, 字元與字串, lifetime 不視為字元 |
| `python` | `py` | `#` 註解, 三引號字串, `True` / `False` / `None` |
| `sql` | | 不分大小寫的關鍵字, `--` 與可巢狀的區塊註解, `''` 跳脫, `"id"`, `` `id` ``, `[id]` 識別字標為 key |
| `shell` | `sh`、`bash`、`zsh` | 空白或行首後的 `#` 註解, 字串, 流程關鍵字 |
| `json`、`yaml` (`yml`)、`toml` | | 字串, 數值, 布林值, `:` 或 `=` 前的名稱標為 key, YAML 與 TOML 只認行首的名稱 |
| `css` | | 區塊註解, 字串與數值 |
| `text` | `plain` | 不上色 |

斷詞只判斷 token 類型, 不產生語法樹, 也不檢查程式碼是否正確, 未閉合的字串或註解會延續到儲存格結尾, 超過 100,000 bytes 的儲存格不上色
token 以 `wb-code-keyword`, `wb-code-string`, `wb-code-number`, `wb-code-boolean`, `wb-code-comment`, `wb-code-key` 標示, 未知的 `lang` 以狀態碼 2 回報可用名稱

## 樣式

內建樣式的授權聲明見 [WBUI-NOTICE.txt](WBUI-NOTICE.txt)

預設使用內建樣式 [src/style](src/style/manifest.json), 它是 Workbench UI `--static --min` 產生的精簡靜態樣式包, 沒有註解, 產品名稱或來源路徑, 報告的樣式列顯示為 `內建樣式 <版本> (SHA-256 <12 碼>)`, 更新時以新的精簡包整份取代 `src/style`, `--style-dir` 指向外觀套件資料夾時改用套件的樣式
頁面標記採用 Workbench UI 靜態版的 class 與 `--wb-*` 變數名稱, 可直接套用其靜態樣式包, 版面補充樣式使用 `rh-` 前綴

外觀套件是一個資料夾, 內含 `manifest.json` 與它指定的樣式檔, 載入時逐項核對:

| `manifest.json` 欄位 | 條件 |
| --- | --- |
| `format` | `static` |
| `entry.styles` | 同資料夾內的樣式檔名, 檔案上限 2 MiB |
| `classes` | 涵蓋頁面用到的每個 class (`REQUIRED_CLASSES`), 以 `-` 結尾的項目視為前綴, 缺少時回報缺了哪些 |
| `assets.<樣式檔名>.sha256` | 與樣式檔內容的 SHA-256 相同 |
| `version` | 顯示在報告的樣式列 |

### 建置時內嵌

建置時設定 `REPORT_HTML_STYLE_DIR` 指向外觀套件, 該套件會通過相同的核對後編進執行檔, 成為預設樣式, 報告的樣式列顯示版本, "建置時內嵌" 與 SHA-256 前 12 碼, `--style-dir` 仍可在執行時覆寫

```sh
REPORT_HTML_STYLE_DIR=/path/to/appearance-package CARGO_TARGET_DIR=/path/outside/this/checkout \
  cargo build --locked --release --manifest-path tools/report-html/Cargo.toml
```

以 path 相依套件使用本函式庫的工具 (例如 code-health) 在同樣的環境變數下建置, 也會內嵌同一份樣式
內嵌後的執行檔與建置輸出含有套件的樣式內容, 依該套件的授權決定能否散布, 建置輸出請用 `CARGO_TARGET_DIR` 放在本儲存庫之外
未設定環境變數時, 執行檔只含 `src/style` 的內建樣式

## 函式庫

```toml
report-html = { path = "../report-html" }
```

```rust
let page = report_html::render(&data, &report_html::Style::builtin())?;
```

| 函式 | 用途 |
| --- | --- |
| `render(&data, &style)` | 產生 HTML 頁面 |
| `markdown(&data)` | 由同一份報告資料產生 Markdown: 標題, 基本資訊, 統計與各分頁的表格 |
| `Style::builtin()`、`Style::load(dir)` | 內建樣式 (或建置時內嵌的套件) 與執行時載入的外觀套件 |
| `new_folder(out, scanned, prefix)` | 建立新的報告資料夾, 省略路徑時放在系統暫存目錄, 並確保位於受掃描的根目錄之外 |
| `escape(text)` | 與頁面相同的跳脫規則 |
| `meta::collect(&facts)`、`meta::missing(&data)`、`meta::rows(&data)`、`meta::parse_time(text)` | 收集共同欄位 (`Facts.at` 指定執行時間), 列出未填的欄位, 依固定順序取得顯示列, 以及解析 RFC 3339 時間 |
| `code::find(lang)`、`code::highlight(text, lang)` | 查詢語言規則, 並產生與 `source` 欄位相同的上色 HTML |
| `output::emit(...)`、`output::write(...)`、`output::parse_formats(...)` | 工具共用的輸出層: 把選定格式寫入新資料夾的 `report.*`, `emit` 另外在標準輸出印出摘要與報告路徑, 省略格式時只寫 `report.md` |

使用範例見 [code-health 的轉換](../code-health/src/html.rs) , [angular-checks](../angular-checks/src/main.rs) 與 [workspace-inspection](../workspace-inspection/src/main.rs)
